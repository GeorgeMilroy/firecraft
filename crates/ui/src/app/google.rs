//! The signed-in Google accounts on Home (UX-360, UX-363, UX-364, CON-024, CON-102, CON-105,
//! CON-106, CON-130, CON-132): each account after the connections, under its address, with its
//! client's name, its state, and its actions; the projects it reaches that no connection reaches
//! yet; adding one of them; and signing the account out.
//!
//! What Home shows of an account comes from `connections.google_account.list`, read with the
//! connections, which sends nothing. An account's projects are asked for only when the user
//! chooses **Show projects** (or once, by itself, right after the account was kept): the listing
//! is `projects.list` with the account, kept here for the session and never stored.

use egui::accesskit::Role;
use egui::{
    Align, CornerRadius, Frame, Id, Layout, Margin, Popup, Response, RichText, Sense, Stroke, Ui,
    UiBuilder,
};
use firecraft_engine::commands::connections::remove::Revocation;
use firecraft_engine::commands::connections::{
    AddOutput, AddProject, AddProjectParams, NotSaved, RemoveCredential, RemoveCredentialOutput,
    RemoveCredentialParams,
};
use firecraft_engine::commands::google::{ListAccounts, ListAccountsOutput, ListAccountsParams};
use firecraft_engine::commands::projects::{List, ListOutput, ListParams, ProjectView};
use firecraft_engine::connections::google::{AccountState, AccountView, ServiceName};
use firecraft_engine::connections::view::Tag;
use firecraft_engine::{
    CONFIRMATION_REQUIRED, Changes, Invocation, Invoker, Options, STORE_UNAVAILABLE, StoreState,
};
use firecraft_i18n::tr;
use firecraft_model::{Category, Error, FactValue};

use super::action::Action;
use super::add::{self, Add, Begin, Start};
use super::kept::ended;
use super::layout::LayoutClass;
use super::screens::Screens;
use super::shell::Via;
use super::view::{self, Load};
use crate::a11y;
use crate::appearance::Look;
use crate::components::chip::{Environment, Status, Tone, chip, environment_tag};
use crate::components::choice::radio_group;
use crate::components::feedback::ErrorReport;
use crate::components::menu::{MenuItem, return_focus_on_close};
use crate::components::overlay::{self, Overlay};
use crate::components::{Button, IconButton, TextField, feedback};
use crate::fonts::{self, Type};
use crate::icons::Icon;
use crate::tokens::color::{Palette, Token};
use crate::tokens::contrast::Ink;
use crate::tokens::{self, radius, space, stroke};
use crate::{ident, wire};

/// The colors the accounts draw (UX-064).
pub const INKS: &[Ink] = &[HEADING, NAME, DETAIL, DIALOG_TEXT, DIALOG_DATA, CANVAS_DATA];
/// The heading of the accounts.
const HEADING: Ink = Ink::text(Token::TextSecondary, &[Token::Canvas]);
/// An account's address and a project's name, on the entry and under the pointer.
const NAME: Ink = Ink::text(Token::Text, &[Token::Surface, Token::Hover]);
/// An account's client and state, a project's ID.
const DETAIL: Ink = Ink::text(Token::TextSecondary, &[Token::Surface, Token::Hover]);
/// The sentences of a dialog.
const DIALOG_TEXT: Ink = Ink::text(Token::Text, &[Token::Raised]);
/// Data in a dialog: a project ID, an address.
const DIALOG_DATA: Ink = Ink::text(Token::TextSecondary, &[Token::Raised]);
/// An address on the canvas: the page where access is removed by hand.
const CANVAS_DATA: Ink = Ink::text(Token::TextSecondary, &[Token::Canvas]);

/// An account's listing of projects, for the session.
enum Listing {
    Running(Invocation<ListOutput>),
    Listed(Box<ListOutput>),
    Failed(ErrorReport),
    Cancelled,
}

/// Adding a project of an account (UX-363, CON-003, CON-102).
#[derive(Default)]
struct Adding {
    overlay: Overlay,
    /// The account, and the project as listed, or `None` for a project ID typed (CON-102).
    target: Option<(AccountView, Option<ProjectView>)>,
    typed: String,
    /// The index of the chosen tag; none at first (CON-003).
    tag: usize,
    running: Option<Invocation<AddOutput>>,
    problem: Option<ErrorReport>,
}

/// Signing an account out (CON-106, CON-109, SEC-124).
#[derive(Default)]
struct SignOut {
    overlay: Overlay,
    target: Option<AccountView>,
    statement: Option<Load<Statement>>,
    asking: Option<Invocation<RemoveCredentialOutput>>,
    running: Option<(String, Invocation<RemoveCredentialOutput>)>,
}

/// What the engine said signing out would do.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Statement {
    /// The refresh token is revoked at Google first; otherwise Google had already ended it.
    revokes: bool,
    /// How many connections go with it.
    connections: u64,
    /// How many other credentials of the same account FireCraft holds.
    others: u64,
    /// The confirmation the engine asks for: the address, or the credential's ID.
    confirm_with: String,
}

/// What signing out ended in, shown above the accounts until the next action.
#[derive(Clone, Debug)]
enum Outcome {
    Said(Status, String),
    /// What failed, as the one place that reports errors made it (ARC-050).
    Failed(ErrorReport),
    /// The revocation could not be confirmed: the page where the access is removed by hand.
    Unconfirmed {
        address: String,
        page: String,
    },
}

/// The accounts as Home shows them.
#[derive(Default)]
pub(crate) struct Accounts {
    load: Option<Load<Vec<AccountView>>>,
    reading: Option<Invocation<ListAccountsOutput>>,
    stale: bool,
    listings: Vec<(String, Listing)>,
    /// Accounts whose projects are listed once, by themselves, as soon as they are read.
    list_soon: Vec<String>,
    adding: Adding,
    sign_out: SignOut,
    outcome: Option<Outcome>,
    /// The connection a project added from an account became, to open at the next frame.
    added: Option<String>,
}

impl Accounts {
    /// Takes in this frame's store `state` and `changes`, asks for the accounts when they are
    /// stale, and takes in what has ended.
    pub(crate) fn follow(
        &mut self,
        engine: &Invoker,
        state: &StoreState,
        changes: &Changes,
        previous: &StoreState,
    ) {
        if !state.is_open() {
            self.load = None;
            self.reading = None;
            self.stale = false;
            self.listings.clear();
            return;
        }
        if self.load.is_none()
            || state != previous
            || !changes.connections.is_empty()
            || changes.erased
            || !changes.cleared.is_empty()
        {
            self.stale = true;
        }
        if let Some(reading) = &mut self.reading
            && let Some(result) = ended(reading)
        {
            self.reading = None;
            match result {
                Ok(output) => {
                    // A listing of an account that went goes with it.
                    self.listings
                        .retain(|(id, _)| output.accounts.iter().any(|account| account.id == *id));
                    self.load = Some(Load::Ready(output.accounts));
                }
                Err(error) if error.code() == STORE_UNAVAILABLE => self.stale = true,
                Err(error) => {
                    self.load = Some(Load::Failed(view::report(
                        &error,
                        &tr!("Your signed-in Google accounts could not be read."),
                    )));
                }
            }
        }
        if self.stale && self.reading.is_none() {
            self.stale = false;
            self.reading = Some(engine.call::<ListAccounts>(ListAccountsParams {}));
        }
        if self.reading.is_none() {
            let soon = std::mem::take(&mut self.list_soon);
            for id in soon {
                if self.account(&id).is_some() {
                    self.list(engine, &id);
                } else {
                    self.list_soon.push(id);
                }
            }
        }
        self.follow_listings();
        self.follow_actions();
    }

    fn follow_listings(&mut self) {
        for (_, listing) in &mut self.listings {
            if let Listing::Running(running) = listing
                && let Some(result) = ended(running)
            {
                // A listing that finds Google ended the sign-in, or that the account is well
                // again, is announced by the engine (`Changes.connections.accounts`), and the
                // accounts are read again then; a listing that changed nothing reads nothing.
                *listing = match result {
                    Ok(output) => Listing::Listed(Box::new(output)),
                    Err(error) if error.category() == Category::Cancelled => Listing::Cancelled,
                    Err(error) => Listing::Failed(view::stated(
                        &error,
                        tr!(
                            "The projects could not be listed: {failure}.",
                            failure = failure(&error)
                        ),
                    )),
                };
            }
        }
    }

    fn follow_actions(&mut self) {
        if let Some(asking) = &mut self.sign_out.asking
            && let Some(result) = ended(asking)
        {
            self.sign_out.asking = None;
            let what = tr!("What signing out would do could not be read.");
            self.sign_out.statement = Some(match result {
                Err(error) => Statement::of(&error)
                    .map_or_else(|| Load::Failed(view::report(&error, &what)), Load::Ready),
                // The engine signs out only with the confirmation; it never ran here.
                Ok(_) => Load::Failed(view::report(
                    &Error::new(Category::Internal, CONFIRMATION_REQUIRED),
                    &what,
                )),
            });
        }
        if let Some((address, running)) = &mut self.sign_out.running
            && let Some(result) = ended(running)
        {
            let address = address.clone();
            self.sign_out.running = None;
            self.stale = true;
            self.outcome = Some(match result {
                Ok(output) => match output.revocation {
                    Some(Revocation::Confirmed) => Outcome::Said(
                        Status::Success,
                        tr!(
                            "{address} is signed out, and Google confirmed that its access ended.",
                            address = address
                        ),
                    ),
                    Some(Revocation::AlreadyEndedByGoogle) => Outcome::Said(
                        Status::Success,
                        tr!(
                            "{address} is signed out. Google had already ended its access, so \
                             nothing was sent.",
                            address = address
                        ),
                    ),
                    Some(Revocation::NotConfirmed) | None => Outcome::Unconfirmed {
                        address,
                        page: output.manual_page.unwrap_or_default().to_owned(),
                    },
                },
                Err(error) => Outcome::Failed(view::stated(
                    &error,
                    tr!(
                        "{address} was not signed out: {failure}.",
                        address = address,
                        failure = failure(&error)
                    ),
                )),
            });
        }
        if let Some(running) = &mut self.adding.running
            && let Some(result) = ended(running)
        {
            self.adding.running = None;
            match result {
                Ok(output) => {
                    if let Some(connection) = &output.connection {
                        let added = self
                            .adding
                            .target
                            .as_ref()
                            .map(|(account, _)| account.id.clone());
                        if let Some(account) = added {
                            self.mark_added(&account, &connection.project_id);
                        }
                        self.adding.target = None;
                        self.added = Some(connection.id.clone());
                    } else if output.not_saved == Some(NotSaved::ProjectUnknown) {
                        self.adding.problem = Some(view::said(tr!(
                            "Google does not know this project for this account, so nothing was \
                             saved. Check the project ID, or type another one."
                        )));
                    } else {
                        self.adding.problem = Some(view::said(tr!(
                            "The project was not added; the test did not let it be saved."
                        )));
                    }
                }
                Err(error) => {
                    self.adding.problem = Some(view::stated(
                        &error,
                        tr!(
                            "The project was not added: {failure}.",
                            failure = failure(&error)
                        ),
                    ));
                }
            }
        }
    }

    /// The accounts, once read.
    pub(crate) fn listed(&self) -> &[AccountView] {
        match &self.load {
            Some(Load::Ready(accounts)) => accounts,
            _ => &[],
        }
    }

    /// Whether the accounts have been read, so that an empty list means there is none.
    pub(crate) const fn read(&self) -> bool {
        matches!(self.load, Some(Load::Ready(_)))
    }

    /// The account `id`, once read.
    pub(crate) fn account(&self, id: &str) -> Option<&AccountView> {
        self.listed().iter().find(|account| account.id == id)
    }

    /// Reads the accounts again at the next frame: one was kept, changed or signed out.
    pub(crate) fn refresh(&mut self) {
        self.stale = true;
    }

    /// The account `id` was just kept: Home lists it, and lists its projects once (UX-363).
    pub(crate) fn kept(&mut self, id: &str) {
        self.stale = true;
        self.list_soon.push(id.to_owned());
    }

    /// Lists the projects of the account `id` (UX-363, CON-024), replacing an earlier listing.
    fn list(&mut self, engine: &Invoker, id: &str) {
        self.outcome = None;
        let running = engine.call::<List>(ListParams {
            connection: None,
            account: Some(id.to_owned()),
            decision: None,
        });
        self.listings.retain(|(listed, _)| listed != id);
        self.listings
            .push((id.to_owned(), Listing::Running(running)));
    }

    fn listing(&self, id: &str) -> Option<&Listing> {
        self.listings
            .iter()
            .find(|(listed, _)| listed == id)
            .map(|(_, listing)| listing)
    }

    /// The project `project` of the account `id` is a connection now: it leaves the account's
    /// "not added" list (UX-363).
    fn mark_added(&mut self, id: &str, project: &str) {
        for (listed, listing) in &mut self.listings {
            if listed == id
                && let Listing::Listed(output) = listing
            {
                for view in &mut output.projects {
                    if view.project_id.details == project {
                        view.added = true;
                    }
                }
            }
        }
    }
}

impl Statement {
    /// The facts of the engine's refusal of a sign-out sent without its confirmation.
    fn of(error: &Error) -> Option<Self> {
        if error.code() != CONFIRMATION_REQUIRED {
            return None;
        }
        let count = |name: &str| match error.fact(name) {
            Some(FactValue::Unsigned(count)) => count,
            _ => 0,
        };
        Some(Self {
            revokes: matches!(error.fact(wire!("revokes")), Some(FactValue::Flag(true))),
            connections: count(wire!("connections")),
            others: count(wire!("other_credentials")),
            confirm_with: error
                .fact(wire!("confirm_with"))
                .and_then(|value| value.as_text().map(str::to_owned))
                .unwrap_or_default(),
        })
    }
}

/// What a failed action says.
fn failure(error: &Error) -> String {
    tr!(
        "{problem}, code {code}",
        problem = view::category_name(error.category()).to_lowercase(),
        code = error.code().as_str()
    )
}

// ----- an account in words ---------------------------------------------------------------------

/// An account's address, cleaned, or that Google named none.
pub(crate) fn address(account: &AccountView) -> String {
    account.address.as_ref().map_or_else(
        || tr!("An account without an address"),
        |shown| shown.shown.clone(),
    )
}

/// The name of an account's client, or that it is gone (CON-133).
fn client_name(account: &AccountView) -> String {
    account
        .client
        .name
        .clone()
        .unwrap_or_else(|| tr!("a client no longer on this device"))
}

/// What an account's state needs, if anything: the action's name and what to begin with.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Need {
    SignInAgain,
    SupplyClient,
    Grant(ServiceName),
}

/// The account's state in words, with its action, or `None` when there is nothing to say.
fn state_of(account: &AccountView) -> Option<(Status, String, Need)> {
    match &account.state {
        AccountState::NeedsAttention { next, .. } if *next == Some(wire!("supply_client")) => {
            Some((
                Status::Danger,
                tr!(
                    "Needs attention: Google refused its OAuth client, or the client is no longer on \
                 this device. Supply the client again."
                ),
                Need::SupplyClient,
            ))
        }
        AccountState::NeedsAttention { code, .. } => Some((
            Status::Danger,
            tr!(
                "Needs attention: Google ended its sign-in (code {code}). Its connections and \
                 their settings are kept; sign in again to use them.",
                code = *code
            ),
            Need::SignInAgain,
        )),
        AccountState::Ready if !account.lists_projects => Some((
            Status::Warning,
            tr!(
                "Its projects cannot be listed: the account did not grant the listing of its \
                 Firebase projects."
            ),
            Need::Grant(ServiceName::Projects),
        )),
        AccountState::Ready => None,
    }
}

/// The accessible name of an account's entry (UX-120, UX-364): its address first.
fn accessible_name(account: &AccountView) -> String {
    let name = tr!(
        "{address}, Google account, client {client}",
        address = address(account),
        client = client_name(account)
    );
    match state_of(account) {
        Some((_, _, Need::Grant(_))) => tr!("{before}, a service not granted", before = name),
        Some(_) => tr!("{before}, needs attention", before = name),
        None => name,
    }
}

/// The text of a listed project: its display name, or its ID when it has none.
fn project_title(project: &ProjectView) -> String {
    project.display_name.as_ref().map_or_else(
        || project.project_id.shown.clone(),
        |name| name.shown.clone(),
    )
}

/// The accessible name of a project not added (UX-364): that it is not added.
fn project_name(project: &ProjectView) -> String {
    tr!(
        "{title}, project {project}, not added",
        title = project_title(project),
        project = project.project_id.shown.as_str()
    )
}

/// Whether `text` is found in `shown`, whatever the case (UX-364, SEC-128).
fn found(shown: &str, text: &str) -> bool {
    let wanted = text.trim().to_lowercase();
    wanted.is_empty() || shown.to_lowercase().contains(&wanted)
}

/// How many entries the accounts add to Home, for the search's threshold (UX-364).
pub(crate) fn entry_count(screens: &Screens) -> usize {
    screens
        .accounts
        .listed()
        .iter()
        .map(|account| {
            let projects = match screens.accounts.listing(&account.id) {
                Some(Listing::Listed(output)) => output
                    .projects
                    .iter()
                    .filter(|project| !project.added)
                    .count(),
                _ => 0,
            };
            projects.saturating_add(1)
        })
        .sum()
}

/// Whether any account, or any project listed under one, matches `search`.
pub(crate) fn any_match(screens: &Screens, search: &str) -> bool {
    screens.accounts.listed().iter().any(|account| {
        found(&address(account), search)
            || match screens.accounts.listing(&account.id) {
                Some(Listing::Listed(output)) => output
                    .projects
                    .iter()
                    .any(|project| !project.added && project_matches(project, search)),
                _ => false,
            }
    })
}

fn project_matches(project: &ProjectView, search: &str) -> bool {
    found(&project.project_id.shown, search) || found(&project_title(project), search)
}

// ----- drawing ---------------------------------------------------------------------------------

/// What the user chose on an account.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Chosen {
    ShowProjects,
    CancelListing,
    Need(Need),
    SignOut,
    Add(Option<ProjectView>),
}

/// The accounts after the connections (UX-363): each with its entry, its actions, and its
/// listing. Returns the entries the arrow keys move through, in the order shown.
pub(crate) fn section(
    ui: &mut Ui,
    screens: &mut Screens,
    search: &str,
    blocked: Option<&str>,
    palette: &Palette,
) -> Vec<Response> {
    let mut entries = Vec::new();
    let accounts: Vec<AccountView> = screens
        .accounts
        .listed()
        .iter()
        .filter(|account| {
            found(&address(account), search)
                || match screens.accounts.listing(&account.id) {
                    Some(Listing::Listed(output)) => output
                        .projects
                        .iter()
                        .any(|project| project_matches(project, search)),
                    _ => false,
                }
        })
        .cloned()
        .collect();
    if accounts.is_empty() {
        return entries;
    }
    ui.add_space(space::M);
    ui.label(
        RichText::new(tr!("Google accounts"))
            .text_style(Type::Caption.style())
            .family(fonts::bold())
            .color(HEADING.color(palette)),
    );
    ui.add_space(space::XS);
    let compact = LayoutClass::of_width(ui.ctx().content_rect().width()) == LayoutClass::Compact;
    let mut chosen: Option<(AccountView, Chosen, Option<Response>)> = None;
    for account in &accounts {
        ui.push_id(account.id.as_str(), |ui| {
            // Once listed, the same action lists again (CON-110).
            let listed = matches!(
                screens.accounts.listing(&account.id),
                Some(Listing::Listed(_))
            );
            let (response, action) = account_entry(ui, account, compact, listed, blocked, palette);
            if let Some(action) = action {
                chosen = Some((account.clone(), action, Some(response.clone())));
            }
            entries.push(response);
            let address_matches = found(&address(account), search);
            let (more, picked) = listing(
                ui,
                screens,
                account,
                search,
                address_matches,
                blocked,
                palette,
            );
            entries.extend(more);
            if let Some(picked) = picked {
                chosen = Some((account.clone(), picked, None));
            }
        });
        ui.add_space(space::S);
    }
    if let Some((account, action, opener)) = chosen {
        act(screens, &account, action, opener.as_ref());
        ui.ctx().request_repaint();
    }
    entries
}

/// What signing out ended in, above the list.
pub(crate) fn outcome(ui: &mut Ui, screens: &mut Screens) {
    match screens.accounts.outcome.clone() {
        None => {}
        Some(Outcome::Said(status, text)) => {
            feedback::banner(ui, status, &text, None);
            ui.add_space(space::S);
        }
        Some(Outcome::Failed(report)) => {
            view::banner(ui, Status::Danger, &report);
            ui.add_space(space::S);
        }
        Some(Outcome::Unconfirmed { address, page }) => {
            feedback::banner(
                ui,
                Status::Warning,
                &tr!(
                    "{address} is signed out of FireCraft, but Google did not confirm that its \
                     access ended. Remove FireCraft's access by hand on this page of your Google \
                     Account:",
                    address = address
                ),
                None,
            );
            add::address(ui, &screens.links(), &page, CANVAS_DATA);
            ui.add_space(space::S);
        }
    }
}

/// An account's entry: its address, client and state, and its actions.
fn account_entry(
    ui: &mut Ui,
    account: &AccountView,
    compact: bool,
    listed: bool,
    blocked: Option<&str>,
    palette: &Palette,
) -> (Response, Option<Chosen>) {
    let mut action = None;
    let name = accessible_name(account);
    let state = state_of(account);
    let scope = ui.scope_builder(
        UiBuilder::new()
            .id_salt((ident!("home-account"), account.id.as_str()))
            .sense(Sense::click())
            .accessibility_role(Role::Button)
            .accessibility_label(name.as_str()),
        |ui| {
            let hovered = ui.response().hovered() || ui.response().has_focus();
            let fill = if hovered {
                palette.hover
            } else {
                palette.surface
            };
            Frame::new()
                .fill(fill)
                .stroke(Stroke::new(stroke::HAIRLINE, palette.border))
                .corner_radius(CornerRadius::same(radius::CONTROL))
                .inner_margin(Margin::same(tokens::margin(space::M)))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal_top(|ui| {
                        let menu_width = if compact {
                            Look::of(ui.ctx()).control_height()
                        } else {
                            0.0
                        };
                        ui.allocate_ui_with_layout(
                            egui::Vec2::new(
                                (ui.available_width() - menu_width - space::S).max(0.0),
                                0.0,
                            ),
                            Layout::top_down(Align::Min),
                            |ui| {
                                ui.label(
                                    Type::Body
                                        .wrapped(address(account))
                                        .family(fonts::bold())
                                        .color(NAME.color(palette)),
                                );
                                ui.label(
                                    Type::Small
                                        .wrapped(tr!(
                                            "Google account · client {client}",
                                            client = client_name(account)
                                        ))
                                        .color(DETAIL.color(palette)),
                                );
                                if let Some((status, text, _)) = &state {
                                    ui.horizontal_wrapped(|ui| {
                                        a11y::icon_label(
                                            ui,
                                            status.icon(),
                                            tokens::icon::XS,
                                            status.color(palette),
                                        );
                                        ui.label(
                                            Type::Small
                                                .wrapped(text.as_str())
                                                .color(NAME.color(palette)),
                                        );
                                    });
                                }
                                if !compact {
                                    ui.add_space(space::XS);
                                    ui.horizontal_wrapped(|ui| {
                                        action = buttons(ui, state.as_ref(), listed, blocked);
                                    });
                                }
                            },
                        );
                        if compact {
                            ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                                action = menu(ui, account, state.as_ref(), listed, blocked);
                            });
                        }
                    });
                });
        },
    );
    let response = scope.response;
    a11y::node(&response, |node| {
        node.set_bounds(a11y::bounds(response.rect));
    });
    // Enter, a click or a tap on the account shows its projects (UX-364).
    if response.clicked() && action.is_none() {
        action = Some(Chosen::ShowProjects);
    }
    (response, action)
}

/// The label of **Show projects**, which is **Refresh the project list** once they were listed:
/// it lists them again, and marks the connections whose project is gone (CON-110).
fn show_label(listed: bool) -> String {
    if listed {
        tr!("Refresh the project list")
    } else {
        tr!("Show projects")
    }
}

/// An account's actions as buttons, in the wider classes.
fn buttons(
    ui: &mut Ui,
    state: Option<&(Status, String, Need)>,
    listed: bool,
    blocked: Option<&str>,
) -> Option<Chosen> {
    let mut chosen = None;
    if let Some((_, _, need)) = state {
        let label = need_label(need);
        if Button::new(label)
            .disabled_if(blocked.map(str::to_owned))
            .show(ui)
            .clicked()
        {
            chosen = Some(Chosen::Need(need.clone()));
        }
    }
    if Button::new(show_label(listed))
        .icon(Icon::Folder)
        .show(ui)
        .clicked()
    {
        chosen = Some(Chosen::ShowProjects);
    }
    if Button::quiet(tr!("Sign out"))
        .disabled_if(blocked.map(str::to_owned))
        .show(ui)
        .clicked()
    {
        chosen = Some(Chosen::SignOut);
    }
    chosen
}

/// The name of the action a state needs.
fn need_label(need: &Need) -> String {
    match need {
        Need::SignInAgain => tr!("Sign in again"),
        Need::SupplyClient => tr!("Supply the client"),
        Need::Grant(_) => tr!("Grant access"),
    }
}

/// An account's actions in a menu, in the Compact class (UX-364).
fn menu(
    ui: &mut Ui,
    account: &AccountView,
    state: Option<&(Status, String, Need)>,
    listed: bool,
    blocked: Option<&str>,
) -> Option<Chosen> {
    let button = IconButton::new(
        Icon::EllipsisVertical,
        tr!("Actions for {address}", address = address(account)),
    )
    .show(ui);
    let mut chosen = None;
    let _ = Popup::menu(&button).show(|ui| {
        ui.set_min_width(tokens::shape::MENU_WIDTH);
        let changing = |item: MenuItem| match blocked {
            Some(reason) => item.disabled(reason),
            None => item,
        };
        if let Some((_, _, need)) = state
            && changing(MenuItem::new(need_label(need))).show(ui).clicked()
        {
            chosen = Some(Chosen::Need(need.clone()));
        }
        if MenuItem::new(show_label(listed))
            .icon(Icon::Folder)
            .show(ui)
            .clicked()
        {
            chosen = Some(Chosen::ShowProjects);
        }
        ui.separator();
        if changing(MenuItem::new(tr!("Sign out")).danger())
            .show(ui)
            .clicked()
        {
            chosen = Some(Chosen::SignOut);
        }
        if chosen.is_some() {
            ui.close();
        }
    });
    return_focus_on_close(ui, &button, Popup::default_response_id(&button));
    chosen
}

/// An account's listing (UX-363, CON-024, CON-102, CON-105): running, the projects not added
/// yet, or why there are none. Returns the entries of the projects and what was chosen.
fn listing(
    ui: &mut Ui,
    screens: &Screens,
    account: &AccountView,
    search: &str,
    address_matches: bool,
    blocked: Option<&str>,
    palette: &Palette,
) -> (Vec<Response>, Option<Chosen>) {
    let mut entries = Vec::new();
    let mut chosen = None;
    let Some(listing) = screens.accounts.listing(&account.id) else {
        return (entries, chosen);
    };
    let indent = space::L;
    ui.add_space(space::XS);
    let type_offer = |ui: &mut Ui, chosen: &mut Option<Chosen>| {
        if Button::quiet(tr!("Type a project ID"))
            .icon(Icon::Pencil)
            .disabled_if(blocked.map(str::to_owned))
            .show(ui)
            .clicked()
        {
            *chosen = Some(Chosen::Add(None));
        }
    };
    ui.horizontal(|ui| {
        ui.add_space(indent);
        ui.vertical(|ui| match listing {
            Listing::Running(_) => {
                ui.horizontal_wrapped(|ui| {
                    let _ = feedback::spinner(ui, &tr!("Listing the account's projects"));
                    if Button::new(tr!("Cancel the listing")).show(ui).clicked() {
                        chosen = Some(Chosen::CancelListing);
                    }
                });
            }
            Listing::Cancelled => {
                say(ui, &tr!("The listing was cancelled."), palette);
            }
            Listing::Failed(report) => {
                view::banner(ui, Status::Danger, report);
                type_offer(ui, &mut chosen);
            }
            Listing::Listed(output) if output.scope_not_granted => {
                feedback::banner(
                    ui,
                    Status::Warning,
                    &tr!(
                        "The account did not grant the listing of its Firebase projects, so \
                         nothing was asked of Google. Grant it, or type a project ID."
                    ),
                    None,
                );
                ui.horizontal_wrapped(|ui| {
                    if Button::new(tr!("Grant access"))
                        .disabled_if(blocked.map(str::to_owned))
                        .show(ui)
                        .clicked()
                    {
                        chosen = Some(Chosen::Need(Need::Grant(ServiceName::Projects)));
                    }
                    type_offer(ui, &mut chosen);
                });
            }
            Listing::Listed(output) if output.refused.is_some() => {
                let refused = output.refused.as_ref();
                let what = refused.map_or_else(String::new, |refused| {
                    match (&refused.permission, &refused.api) {
                        (Some(permission), _) => tr!(
                            "Google refused to list the projects: the permission {permission} is \
                             missing.",
                            permission = permission.shown.as_str()
                        ),
                        (None, Some(api)) => tr!(
                            "Google refused to list the projects: the API {api} is not enabled \
                             in the project it counted the request against.",
                            api = api.shown.as_str()
                        ),
                        (None, None) => tr!(
                            "Google refused to list the projects (code {code}).",
                            code = refused.code
                        ),
                    }
                });
                feedback::banner(
                    ui,
                    Status::Danger,
                    &tr!("{what} You can still type a project ID.", what = what),
                    None,
                );
                type_offer(ui, &mut chosen);
            }
            Listing::Listed(output) => {
                if !output.complete {
                    let _ = view::partial(
                        ui,
                        &tr!(
                            "The listing stopped after {pages} pages, so it is incomplete. Type \
                             a project ID if yours is not here.",
                            pages = output.pages.to_string()
                        ),
                        None,
                    );
                }
                let shown: Vec<&ProjectView> = output
                    .projects
                    .iter()
                    .filter(|project| !project.added)
                    .filter(|project| address_matches || project_matches(project, search))
                    .collect();
                if shown.is_empty() {
                    say(
                        ui,
                        &if output.projects.is_empty() {
                            tr!("This account reaches no Firebase project.")
                        } else {
                            tr!("Every project of this account that matches is on Home already.")
                        },
                        palette,
                    );
                }
                for project in shown {
                    let (response, picked) = project_entry(ui, project, palette);
                    if picked {
                        chosen = Some(Chosen::Add(Some(project.clone())));
                    }
                    entries.push(response);
                    ui.add_space(space::XS);
                }
                type_offer(ui, &mut chosen);
            }
        });
    });
    (entries, chosen)
}

fn say(ui: &mut Ui, text: &str, palette: &Palette) {
    ui.label(Type::Small.wrapped(text).color(HEADING.color(palette)));
}

/// A project not added yet: its display name and project ID, marked "not added".
fn project_entry(ui: &mut Ui, project: &ProjectView, palette: &Palette) -> (Response, bool) {
    let name = project_name(project);
    let scope = ui.scope_builder(
        UiBuilder::new()
            .id_salt((
                ident!("home-listed-project"),
                project.project_id.details.as_str(),
            ))
            .sense(Sense::click())
            .accessibility_role(Role::Button)
            .accessibility_label(name.as_str()),
        |ui| {
            let hovered = ui.response().hovered() || ui.response().has_focus();
            let fill = if hovered {
                palette.hover
            } else {
                palette.surface
            };
            Frame::new()
                .fill(fill)
                .stroke(Stroke::new(stroke::HAIRLINE, palette.border))
                .corner_radius(CornerRadius::same(radius::CONTROL))
                .inner_margin(Margin::same(tokens::margin(space::S)))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            Type::Body
                                .wrapped(project_title(project))
                                .color(NAME.color(palette)),
                        );
                        let _ = chip(ui, &tr!("Not added"), None, Tone::Neutral);
                    });
                    ui.label(
                        RichText::new(project.project_id.shown.as_str())
                            .text_style(Type::Mono.style())
                            .color(DETAIL.color(palette)),
                    );
                });
        },
    );
    let response = scope.response;
    a11y::node(&response, |node| {
        node.set_bounds(a11y::bounds(response.rect));
    });
    let clicked = response.clicked();
    (response, clicked)
}

/// Asks the shell for what was chosen on `account` (ARC-034): each choice acts on the account,
/// so it goes through [`Action`] and the shell performs it.
fn act(screens: &mut Screens, account: &AccountView, action: Chosen, opener: Option<&Response>) {
    let id = account.id.clone();
    let asked = match action {
        Chosen::ShowProjects => Action::ListProjects(id),
        Chosen::CancelListing => Action::CancelProjectList(id),
        Chosen::Need(Need::SignInAgain) => Action::SignInAgain(id),
        Chosen::Need(Need::SupplyClient) => Action::SupplyClient(id),
        Chosen::Need(Need::Grant(service)) => Action::GrantAccess(id, service),
        Chosen::SignOut => Action::SignOut(id),
        Chosen::Add(project) => {
            Action::AddFromAccount(id, project.map(|project| project.project_id.details))
        }
    };
    let via = opener.map_or_else(Via::default, Via::opened_by);
    screens.asked.push((asked, via));
}

/// Lists the projects of the account `id` (CON-024), or lists them again (CON-110).
pub(crate) fn list_projects(screens: &mut Screens, id: &str) {
    let engine = screens.engine.clone();
    screens.accounts.list(&engine, id);
}

/// Stops the listing of the account `id`, if it runs.
pub(crate) fn cancel_listing(screens: &Screens, id: &str) {
    if let Some(Listing::Running(running)) = screens.accounts.listing(id) {
        running.cancel();
    }
}

/// Opens Google sign-in for the account `id` as its state needs (CON-130, CON-133, CON-105):
/// again, with its client supplied again, or for one more service.
pub(crate) fn begin(screens: &mut Screens, id: &str, need: Option<ServiceName>, client: bool) {
    let Some(account) = screens.accounts.account(id).cloned() else {
        return;
    };
    if screens.adding.is_some() {
        return;
    }
    let begin = match (need, client) {
        (Some(service), _) => Begin::Grant {
            account: account.id.clone(),
            service: Some(service),
        },
        (None, true) => Begin::SupplyClient {
            client: account.client.id.clone(),
        },
        (None, false) => Begin::Again {
            account: account.id.clone(),
        },
    };
    screens.adding = Some(Add::new(Start::Google(begin)));
}

/// Opens the settings of a new connection to a project of the account `id` (CON-024): the
/// project `project` of its listing, or one to type when it is `None` or no longer listed.
pub(crate) fn ask_add(screens: &mut Screens, id: &str, project: Option<&str>) {
    let Some(account) = screens.accounts.account(id).cloned() else {
        return;
    };
    let project = project.and_then(|wanted| match screens.accounts.listing(id) {
        Some(Listing::Listed(output)) => output
            .projects
            .iter()
            .find(|listed| listed.project_id.details == wanted)
            .cloned(),
        _ => None,
    });
    let adding = &mut screens.accounts.adding;
    adding.target = Some((account, project));
    adding.typed.clear();
    adding.tag = usize::MAX;
    adding.problem = None;
    adding.overlay.open_for(None);
}

/// Asks what signing `account` out would do, and opens its confirmation.
fn open_sign_out(screens: &mut Screens, account: &AccountView, opener: Option<egui::Id>) {
    let sign_out = &mut screens.accounts.sign_out;
    sign_out.target = Some(account.clone());
    sign_out.statement = Some(Load::Loading);
    sign_out.asking = Some(
        screens
            .engine
            .call::<RemoveCredential>(RemoveCredentialParams {
                connection: None,
                account: Some(account.id.clone()),
            }),
    );
    sign_out.overlay.open_for(opener);
    screens.accounts.outcome = None;
}

/// Opens the sign-out of the account `id`, as its entry on Home does: from a connection of the
/// account, removing its credential is signing it out (CON-109).
pub(crate) fn sign_out(screens: &mut Screens, id: &str, opener: Option<egui::Id>) {
    if let Some(account) = screens.accounts.account(id).cloned() {
        open_sign_out(screens, &account, opener);
    }
}

// ----- the dialogs -----------------------------------------------------------------------------

/// The dialogs of the accounts, drawn every frame whatever the workspace shows.
pub(crate) fn dialogs(ctx: &egui::Context, screens: &mut Screens) {
    add_dialog(ctx, screens);
    sign_out_dialog(ctx, screens);
    // The saved connection opens once the connections, read again, have it (UX-361).
    if let Some(added) = screens.accounts.added.clone()
        && screens.connections.get(&added).is_some()
    {
        screens.accounts.added = None;
        screens.saved = Some(added);
    }
}

fn dialog_text(ui: &mut Ui, text: &str) {
    let palette = *Palette::of(ui.visuals().dark_mode);
    ui.label(Type::Body.wrapped(text).color(DIALOG_TEXT.color(&palette)));
    ui.add_space(space::S);
}

/// The design system's environment of `tag`.
const fn environment(tag: Tag) -> Environment {
    match tag {
        Tag::Production => Environment::Production,
        Tag::Staging => Environment::Staging,
        Tag::Development => Environment::Development,
        Tag::Local => Environment::Local,
    }
}

/// The tags a project of an account may have: Local is the emulators' (CON-033).
const TAGS: [Tag; 3] = [Tag::Production, Tag::Staging, Tag::Development];

/// Adding a project of an account (UX-363): the project ID in full above its display name, and
/// the environment tag with none chosen (CON-003). Listed or typed, it is tested before it is
/// saved (CON-002, CON-102).
fn add_dialog(ctx: &egui::Context, screens: &mut Screens) {
    let adding = &mut screens.accounts.adding;
    let Some((account, project)) = adding.target.clone() else {
        return;
    };
    let running = adding.running.is_some();
    let title = match &project {
        Some(project) => tr!("Add {project}", project = project.project_id.shown.as_str()),
        None => tr!("Add a project of {address}", address = address(&account)),
    };
    let form = std::cell::RefCell::new((adding.typed.clone(), adding.tag));
    let problem = adding.problem.clone();
    let answer = overlay::decision(
        ctx,
        Id::unique(ident!("home-account-add-dialog")),
        &title,
        &mut adding.overlay,
        |ui| {
            let palette = *Palette::of(ui.visuals().dark_mode);
            if let Some(problem) = &problem {
                view::banner(ui, Status::Danger, problem);
                ui.add_space(space::S);
            }
            match &project {
                Some(project) => {
                    ui.add(
                        egui::Label::new(
                            RichText::new(project.project_id.details.as_str())
                                .text_style(Type::Mono.style())
                                .color(DIALOG_DATA.color(&palette)),
                        )
                        .selectable(true),
                    );
                    if let Some(name) = &project.display_name {
                        dialog_text(ui, &name.shown);
                    }
                    dialog_text(
                        ui,
                        &tr!(
                            "It becomes a connection that uses {address}'s sign-in.",
                            address = address(&account)
                        ),
                    );
                }
                None => {
                    dialog_text(
                        ui,
                        &tr!(
                            "A project {address} can reach, which the listing did not show. \
                             FireCraft tests it before it is saved.",
                            address = address(&account)
                        ),
                    );
                    let _ = TextField::new(tr!("Project ID"), &mut form.borrow_mut().0).show(ui);
                }
            }
            let options: Vec<String> = TAGS.iter().map(|tag| environment(*tag).name()).collect();
            let tag = {
                let mut form = form.borrow_mut();
                let _ = radio_group(ui, &tr!("Environment"), &mut form.1, &options, None);
                form.1
            };
            if let Some(chosen) = TAGS.get(tag) {
                let _ = environment_tag(ui, environment(*chosen));
            }
            if running {
                let _ = feedback::spinner(ui, &tr!("Adding the project"));
            }
        },
        |ui, first| {
            let cancel = Button::new(tr!("Cancel")).show(ui);
            if first {
                cancel.request_focus();
            }
            let (typed, tag) = form.borrow().clone();
            let missing = if project.is_none() && typed.trim().is_empty() {
                Some(tr!("Enter the project ID first."))
            } else if TAGS.get(tag).is_none() {
                Some(tr!("Choose an environment tag first."))
            } else {
                running.then(|| tr!("Wait until it is added."))
            };
            let add = Button::primary(tr!("Add and open"))
                .disabled_if(missing)
                .show(ui);
            (add.clicked(), cancel.clicked())
        },
    );
    let (typed, tag) = form.into_inner();
    adding.typed = typed;
    adding.tag = tag;
    let Some((add, cancelled)) = answer else {
        if !adding.overlay.is_open() {
            if let Some(running) = adding.running.take() {
                running.cancel();
            }
            adding.target = None;
        }
        return;
    };
    if add && let Some(environment) = TAGS.get(adding.tag).copied() {
        // Listed or typed, the project is tested before it is saved (CON-002, CON-102).
        let project_id = match &project {
            Some(project) => project.project_id.details.clone(),
            None => adding.typed.trim().to_owned(),
        };
        adding.problem = None;
        adding.running = Some(screens.engine.call::<AddProject>(AddProjectParams {
            from: None,
            account: Some(account.id.clone()),
            project_id,
            name: None,
            environment: Some(environment),
            read_only: false,
        }));
    }
    if cancelled {
        if let Some(running) = adding.running.take() {
            running.cancel();
        }
        adding.overlay.close(ctx);
        adding.target = None;
    }
    if adding.target.is_none() && adding.overlay.is_open() {
        adding.overlay.close(ctx);
    }
}

/// The confirmation of **Sign out** (CON-106, CON-109, SEC-124): what revoking ends, the other
/// credentials of the same account, the connections removed with it; Cancel has the first focus,
/// and the confirmation sent is the one the engine asked for.
fn sign_out_dialog(ctx: &egui::Context, screens: &mut Screens) {
    let names: Vec<(String, String)> = screens
        .connections
        .listed()
        .iter()
        .map(|view| (view.id.clone(), view.name.clone()))
        .collect();
    let sign_out = &mut screens.accounts.sign_out;
    let Some(target) = sign_out.target.clone() else {
        return;
    };
    let statement = sign_out.statement.clone();
    let who = address(&target);
    let connections: Vec<String> = target
        .connections
        .iter()
        .filter_map(|id| {
            names
                .iter()
                .find(|(known, _)| known == id)
                .map(|(_, name)| name.clone())
        })
        .collect();
    let answer = overlay::decision(
        ctx,
        Id::unique(ident!("home-sign-out-dialog")),
        &tr!("Sign out {address}?", address = who.as_str()),
        &mut sign_out.overlay,
        |ui| match &statement {
            None | Some(Load::Loading) => {
                view::loading(ui, &tr!("Reading what signing out would do"));
            }
            Some(Load::Failed(report)) => {
                let _ = feedback::error_panel(ui, report);
            }
            Some(Load::Ready(statement)) => {
                if statement.revokes {
                    dialog_text(
                        ui,
                        &tr!(
                            "FireCraft asks Google to end its access for {address} first. That \
                             ends every sign-in of this account with any client of the same \
                             Google Cloud project, on any device.",
                            address = who.as_str()
                        ),
                    );
                } else {
                    dialog_text(
                        ui,
                        &tr!(
                            "Google has already ended the access of {address}, so nothing is \
                             sent to Google.",
                            address = who.as_str()
                        ),
                    );
                }
                if statement.others > 0 {
                    dialog_text(
                        ui,
                        &tr!(
                            one: "FireCraft holds {count} other sign-in of this account, with \
                                  another client: it ends too if its client belongs to the same \
                                  Google Cloud project.",
                            other: "FireCraft holds {count} other sign-ins of this account, with \
                                    other clients: each ends too if its client belongs to the \
                                    same Google Cloud project.",
                            count = statement.others,
                        ),
                    );
                }
                if statement.connections == 0 {
                    dialog_text(ui, &tr!("No connection uses this account."));
                } else {
                    dialog_text(
                        ui,
                        &tr!(
                            one: "{count} connection is removed with it: {names}.",
                            other: "{count} connections are removed with it: {names}.",
                            count = statement.connections,
                            names = connections.join(", "),
                        ),
                    );
                }
                dialog_text(
                    ui,
                    &tr!(
                        "Its sign-in is destroyed on this device whatever Google answers. This \
                         cannot be undone."
                    ),
                );
            }
        },
        |ui, first| {
            let cancel = Button::new(tr!("Cancel")).show(ui);
            if first {
                cancel.request_focus();
            }
            let ready = matches!(statement, Some(Load::Ready(_)));
            let confirm = Button::danger(tr!("Sign out"))
                .disabled_if((!ready).then(|| tr!("Wait until it says what signing out does.")))
                .show(ui);
            (confirm.clicked(), cancel.clicked())
        },
    );
    let Some((confirmed, cancelled)) = answer else {
        if !sign_out.overlay.is_open() {
            sign_out.target = None;
            sign_out.asking = None;
        }
        return;
    };
    if confirmed && let Some(Load::Ready(statement)) = &sign_out.statement {
        // The engine names what it asks for; the user does not type it (SEC-124).
        let options = Options::default().confirmed(statement.confirm_text(&target));
        let running = screens.engine.call_with::<RemoveCredential>(
            RemoveCredentialParams {
                connection: None,
                account: Some(target.id.clone()),
            },
            options,
        );
        sign_out.running = Some((who.clone(), running));
    }
    if confirmed || cancelled {
        sign_out.overlay.close(ctx);
        sign_out.asking = None;
        sign_out.target = None;
    }
}

impl Statement {
    /// The confirmation the engine asked for: the account's address, or its credential's ID
    /// when Google named none (SEC-124).
    fn confirm_text(&self, account: &AccountView) -> String {
        if self.confirm_with == wire!("account_id") {
            account.id.clone()
        } else {
            account
                .address
                .as_ref()
                .map(|shown| shown.details.clone())
                .unwrap_or_default()
        }
    }
}
