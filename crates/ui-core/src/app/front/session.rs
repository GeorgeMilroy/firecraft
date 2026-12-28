//! The open panes and tabs from one start of the app to the next (UX-024): read once when the
//! saved data is open, and saved when they changed, at most once a second.
//!
//! A restored tab reads nothing. What the record holds may be damaged, or of a build or a
//! connection that is not there: it is shown as text only, and a record beyond the bounds of
//! UX-024 counts as one that cannot be read. A tab whose connection cannot be read stays in its
//! place, says so and is saved again unchanged.

use std::collections::BTreeSet;
use std::time::Duration;

use firecraft_engine::commands::data::DataFamily;
use firecraft_engine::commands::view_state::{MAX_VIEW_BYTES, Service, ViewState};
use firecraft_engine::commands::workspace_session::{
    self as saved, Focused, GetOutput, GetParams, Panes, SESSION_UNREADABLE, SaveOutput,
    SaveParams, SessionView,
};
use firecraft_engine::{Changes, Invocation, StoreState};
use firecraft_i18n::tr;
use firecraft_model::UtcTime;

use super::Front;
use super::activity::{Timing, Wait};
use crate::app::following::ended;
use crate::app::shell::Destination;
use crate::app::view::Load;
use crate::app::workspace::model::{
    Direction, KindId, Session, SessionFocus, SessionLayout, SessionTab, Workspace,
};
use crate::tokens::workspace::{
    LAST_RUN_WAIT, RATIO_WHOLE, RESTORED_SEGMENTS, RESTORED_TABS, RESTORED_TEXT, SESSION_PAUSE,
    SESSION_TRIES, SPLIT_RATIO, TITLE_CHARACTERS,
};
use crate::wire;

/// What is known of the saved session.
#[derive(Default)]
enum Phase {
    /// It was not asked for yet.
    #[default]
    Unread,
    Reading(Invocation<GetOutput>),
    /// It could not be read a few times. It is asked for again when the user says so, or when
    /// the open tabs are not `beside` it any more.
    Unanswered {
        code: &'static str,
        beside: Session,
    },
    /// What is open may be saved.
    Open,
    /// The record cannot be read, and stays as it is until the user deletes it.
    Unreadable,
}

/// See the module documentation.
#[derive(Default)]
pub struct Keeper {
    phase: Phase,
    /// How often reading it was refused.
    unanswered: u8,
    /// What was sent last.
    kept: Option<Session>,
    /// The user cleared what was saved, and nothing was saved since.
    cleared: bool,
    /// What was saved is being removed, or was until just now: a save would write it again.
    removing: bool,
    wait: Wait,
    /// When the pause before the next save is over.
    due: Option<UtcTime>,
    saving: Option<Invocation<SaveOutput>>,
    /// How often what was sent last was refused.
    refused: u8,
    /// While the app closes: how long it still waits for a run to say which entry of the history
    /// it became. Without a time left, it waits no more.
    closing: Option<Wait>,
    /// The connections of restored tabs whose own records cannot be read, as far as is known.
    withheld: BTreeSet<String>,
}

impl std::fmt::Debug for Keeper {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct(wire!("keeper"))
            .field(wire!("saving"), &self.saving.is_some())
            .finish_non_exhaustive()
    }
}

impl Keeper {
    /// Why the tabs of the last time are not here, and none are saved, when that is so.
    #[must_use]
    pub fn problem(&self) -> Option<String> {
        match &self.phase {
            Phase::Unreadable => Some(tr!(
                "The tabs of last time could not be read, and none are saved now (code {code}). \
                 To have tabs saved again, clear the open tabs and panes under Settings, Data.",
                code = SESSION_UNREADABLE.as_str()
            )),
            Phase::Unanswered { code, .. } => Some(tr!(
                "The tabs of last time could not be read just now, and none are saved until they \
                 can be (code {code}). They come back only while no other tab is open.",
                code = *code
            )),
            _ => None,
        }
    }

    /// Whether reading them once more may help.
    #[must_use]
    pub const fn can_be_read_again(&self) -> bool {
        matches!(self.phase, Phase::Unanswered { .. })
    }

    /// Whether the connection `id` is saved and cannot be read: its tabs wait for it (LOC-015).
    #[must_use]
    pub fn withholds(&self, id: &str) -> bool {
        self.withheld.contains(id)
    }

    /// How long the next save still waits for its time, when one does.
    #[must_use]
    pub fn due_in(&self, now: UtcTime) -> Option<Duration> {
        let left = self
            .due?
            .millis_since_epoch()
            .saturating_sub(now.millis_since_epoch());
        Some(Duration::from_millis(u64::try_from(left).unwrap_or(0)))
    }
}

/// Between the members of a view state in one text. JSON writes no control character as it is.
const APART: char = '\u{1f}';

/// A view state as one text, which the workspace keeps and does not read.
pub(in crate::app::front) fn view_joined(view: ViewState) -> String {
    let filter = view.filter.unwrap_or_default();
    let members = [
        view.view_kind,
        view.columns,
        view.sort,
        filter,
        view.preview,
    ];
    members.join(&APART.to_string())
}

/// What [`view_joined`] joined.
pub(in crate::app::front) fn view_split(text: &str) -> Option<ViewState> {
    let mut members = text.split(APART).map(str::to_owned);
    let state = ViewState {
        view_kind: members.next()?,
        columns: members.next()?,
        sort: members.next()?,
        filter: Some(members.next()?).filter(|filter| !filter.is_empty()),
        preview: members.next()?,
    };
    members.next().is_none().then_some(state)
}

/// Whether `tab` keeps the bounds of a record (UX-024). A tab beyond them is never written, and
/// a record that holds one is of no build of this app.
fn is_bounded(tab: &saved::Tab) -> bool {
    let texts = [
        Some(&tab.connection),
        tab.database.as_ref(),
        Some(&tab.tab_type),
        Some(&tab.path),
        tab.saved_view.as_ref(),
    ];
    let mut texts = texts.into_iter().flatten();
    let view = tab.view.as_ref().map_or(0, |view| {
        let members = [&view.view_kind, &view.columns, &view.sort, &view.preview];
        let members = members.into_iter().chain(view.filter.as_ref());
        members.fold(0_usize, |size, text| size.saturating_add(text.len()))
    });
    // The path of a document below a hundred collections has two hundred segments (FS-007).
    let deep = tab.service == Service::Firestore && tab.path.split('/').count() > RESTORED_SEGMENTS;
    texts.all(|text| text.len() <= RESTORED_TEXT) && view <= MAX_VIEW_BYTES && !deep
}

/// A tab of the record as the workspace takes it; none when it is beyond the bounds.
fn tab_read(tab: saved::Tab) -> Option<SessionTab> {
    if !is_bounded(&tab) {
        return None;
    }
    // The overview belongs to no service, which the record cannot say.
    let overview = KindId::named(tab.tab_type.as_str()).is_overview();
    let service = match tab.service {
        Service::Firestore => wire!("firestore"),
        Service::Storage => wire!("storage"),
        Service::Database => wire!("database"),
    };
    Some(SessionTab {
        connection: tab.connection,
        database: tab.database.filter(|_| !overview),
        service: (!overview).then(|| service.to_owned()),
        kind: tab.tab_type,
        path: Some(tab.path).filter(|path| !path.is_empty() && !overview),
        page_size: tab.page_size,
        query: tab.query,
        view: tab.view.map(|view| view_joined(view).into()),
        saved_view: tab.saved_view,
        title: tab.title.map(|title| {
            let title = title.chars();
            title.take(TITLE_CHARACTERS).collect()
        }),
        pinned: tab.pinned,
    })
}

/// The parts of the record, with `room` for so many tabs; none when it is beyond the bounds. The
/// engine refuses a tree that is deeper than four panes make, so the way down is short.
fn layout_read(panes: Panes, room: &mut usize) -> Option<SessionLayout> {
    Some(match panes {
        Panes::Pane { tabs } => {
            *room = room.checked_sub(tabs.len())?;
            let tabs: Option<Vec<_>> = tabs.into_iter().map(tab_read).collect();
            SessionLayout::Pane(tabs?)
        }
        Panes::Split {
            direction,
            ratio,
            first,
            second,
        } => SessionLayout::Split {
            direction: match direction {
                saved::Direction::Horizontal => Direction::Right,
                saved::Direction::Vertical => Direction::Below,
            },
            ratio: f32::from(ratio) / RATIO_WHOLE,
            first: Box::new(layout_read(*first, room)?),
            second: Box::new(layout_read(*second, room)?),
        },
    })
}

fn session_read(view: SessionView) -> Option<Session> {
    let mut room = RESTORED_TABS;
    let at = |place: u32| usize::try_from(place).unwrap_or(usize::MAX);
    Some(Session {
        layout: layout_read(view.panes, &mut room)?,
        focused: view.focused.map(|focused| SessionFocus {
            pane: at(focused.pane),
            tab: at(focused.tab),
        }),
    })
}

fn tab_written(tab: &SessionTab) -> saved::Tab {
    let service = match tab.service.as_deref() {
        Some(name) if name == wire!("storage") => Service::Storage,
        Some(name) if name == wire!("database") => Service::Database,
        _ => Service::Firestore,
    };
    let view = tab.view.as_deref();
    saved::Tab {
        connection: tab.connection.clone(),
        database: tab.database.clone(),
        service,
        tab_type: tab.kind.clone(),
        path: tab.path.clone().unwrap_or_default(),
        page_size: tab.page_size,
        query: tab.query,
        view: view.and_then(view_split),
        saved_view: tab.saved_view.clone(),
        title: tab.title.clone(),
        pinned: tab.pinned,
    }
}

/// A share between 0 and 1 in ten-thousandths.
fn ratio_written(ratio: f32) -> u16 {
    let share = if ratio.is_finite() {
        ratio.clamp(0.0, 1.0)
    } else {
        SPLIT_RATIO
    };
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "between 0 and 10,000"
    )]
    let parts = (share * RATIO_WHOLE).round() as u16;
    parts
}

/// The parts as they are saved: what is beyond the bounds of a record is left out, so that the
/// record can be read again.
fn layout_written(layout: &SessionLayout, room: &mut usize) -> Panes {
    match layout {
        SessionLayout::Pane(tabs) => {
            let tabs = tabs.iter().map(tab_written).filter(is_bounded);
            let tabs: Vec<_> = tabs.take(*room).collect();
            *room = room.saturating_sub(tabs.len());
            Panes::Pane { tabs }
        }
        SessionLayout::Split {
            direction,
            ratio,
            first,
            second,
        } => Panes::Split {
            direction: match direction {
                Direction::Right => saved::Direction::Horizontal,
                Direction::Below => saved::Direction::Vertical,
            },
            ratio: ratio_written(*ratio),
            first: Box::new(layout_written(first, room)),
            second: Box::new(layout_written(second, room)),
        },
    }
}

fn session_written(session: &Session) -> SessionView {
    let at = |place: usize| u32::try_from(place).unwrap_or(u32::MAX);
    let mut room = RESTORED_TABS;
    SessionView {
        panes: layout_written(&session.layout, &mut room),
        focused: session.focused.map(|focused| Focused {
            pane: at(focused.pane),
            tab: at(focused.tab),
        }),
    }
}

impl Front {
    /// Holds the saving of the open tabs while the saved ones are removed, and until what that
    /// changed was taken in: they were being removed at the last look when this `was` so.
    pub(super) fn follow_removing(&mut self, was: bool) {
        self.session.removing = was || self.data.removes_tabs();
        if was && !self.data.removes_tabs() {
            // Its change is taken in with the next wake at the latest.
            self.wake.notify();
        }
    }

    /// Whether nothing of the open tabs may be written now.
    fn is_removing_session(&self) -> bool {
        self.session.removing || self.data.removes_tabs()
    }

    /// Reads the session once the saved data is open, restores it, and saves what changed since.
    pub(super) fn follow_session(&mut self, state: &StoreState, changes: &Changes) {
        let family = DataFamily::WorkspaceSession;
        if changes.erased || changes.cleared.contains(family.id().as_str()) {
            // The record that could not be read is gone with it.
            if matches!(
                self.session.phase,
                Phase::Unreadable | Phase::Unanswered { .. }
            ) {
                self.session.phase = Phase::Open;
            }
            // What was cleared stays so until the tabs change. What there was to say of them until
            // now is no change.
            let _ = self
                .firestore
                .note_details(&mut self.workspace, &self.connections);
            self.session.kept = Some(self.workspace.session());
            self.session.refused = 0;
            self.session.cleared = true;
        }
        let opened = matches!(
            state,
            StoreState::Ready { .. } | StoreState::ReadOnly { .. }
        );
        // A tab is restored with the connection that it is of.
        let listed = matches!(self.connections.load(), Some(Load::Ready(_)));
        if !opened {
            // Its state says why nothing is read. Once it is open, that is tried anew.
            self.session.unanswered = 0;
        }
        if let Phase::Unanswered { beside, .. } = &self.session.phase
            && (!opened || *beside != self.workspace.session())
        {
            self.read_session_again();
        }
        let unread = matches!(self.session.phase, Phase::Unread);
        let reads = unread && opened && listed && self.is_pause_over();
        match &mut self.session.phase {
            Phase::Unread if reads => {
                let reading = self.engine.call::<saved::Get>(GetParams {});
                self.session.phase = Phase::Reading(reading);
            }
            Phase::Reading(reading) => {
                if let Some(result) = ended(reading) {
                    self.session.phase = Phase::Open;
                    match result {
                        Ok(GetOutput {
                            session: Some(view),
                        }) => self.restore(view),
                        Ok(_) => {}
                        Err(error) if error.code() == SESSION_UNREADABLE => {
                            self.session.phase = Phase::Unreadable;
                        }
                        // A passing error: it is asked for again after a pause, a few times.
                        Err(error) => self.session_unanswered(error.code().as_str()),
                    }
                }
            }
            _ => {}
        }
        self.note_session();
    }

    /// Whether the time that this waits for is over.
    fn is_pause_over(&mut self) -> bool {
        self.session.wait.is_over(Timing {
            clock: &self.clock,
            spawner: &self.spawner,
            wake: &self.wake,
        })
    }

    /// The record could not be read, for a reason that may pass.
    fn session_unanswered(&mut self, code: &'static str) {
        self.session.unanswered = self.session.unanswered.saturating_add(1);
        if self.session.unanswered < SESSION_TRIES {
            self.session.phase = Phase::Unread;
            self.session.wait = Wait::Begins(SESSION_PAUSE);
            // The time begins now.
            let _ = self.is_pause_over();
        } else {
            let beside = self.workspace.session();
            self.session.phase = Phase::Unanswered { code, beside };
        }
    }

    /// Reads the open tabs of the last time once more, after they could not be read.
    pub(super) fn read_session_again(&mut self) {
        if self.session.can_be_read_again() {
            self.session.phase = Phase::Unread;
            self.session.unanswered = 0;
        }
    }

    /// Puts the saved tabs in place, unless the user opened one meanwhile. A record that cannot be
    /// read is found out either way, so that it is not saved over.
    fn restore(&mut self, view: SessionView) {
        let restored = session_read(view)
            .and_then(|session| Workspace::from_session(&session, &self.workspace).ok());
        let Some(mut restored) = restored else {
            self.session.phase = Phase::Unreadable;
            return;
        };
        if !self.workspace.is_empty() {
            return;
        }
        let connections = restored.connections().into_iter();
        let missing: BTreeSet<String> = connections
            .filter(|id| self.connections.get(id).is_none())
            .map(str::to_owned)
            .collect();
        // The engine gives no tab of a connection that was removed, so one that is not listed
        // cannot be read.
        if self.connections.has_unreadable() {
            self.session.withheld = missing;
        } else {
            for id in missing {
                let _ = restored.remove_connection(&id);
            }
        }
        if restored.is_empty() {
            return;
        }
        self.workspace = restored;
        let there = |id: &str| self.connections.get(id).is_some();
        self.firestore
            .restore(&self.engine, &self.workspace, &self.connections, there);
        self.session.kept = Some(self.workspace.session());
        self.active = self
            .workspace
            .focused_tab()
            .map(|tab| tab.visit().place.connection.clone());
        // The user may have gone on to Settings while it was read.
        if self.destination == Destination::Start {
            self.destination = Destination::Overview;
        }
    }

    /// Lets the tabs whose connection could not be read go on with it once it can be, and gives
    /// up waiting when nothing is unreadable any more.
    pub(super) fn follow_withheld(&mut self) {
        if self.session.withheld.is_empty()
            || !matches!(self.connections.load(), Some(Load::Ready(_)))
        {
            return;
        }
        let (there, missing): (BTreeSet<String>, BTreeSet<String>) =
            std::mem::take(&mut self.session.withheld)
                .into_iter()
                .partition(|id| self.connections.get(id).is_some());
        if self.connections.has_unreadable() {
            self.session.withheld = missing;
        }
        if !there.is_empty() {
            let there = |id: &str| there.contains(id);
            self.firestore
                .restore(&self.engine, &self.workspace, &self.connections, there);
        }
    }

    /// Whether what is open can be saved now.
    fn keeps_session(&self) -> bool {
        matches!(self.session.phase, Phase::Open) && matches!(self.state, StoreState::Ready { .. })
    }

    /// Saves the open tabs when they changed, once the pause that then begins is over, and goes
    /// on closing the app when that waited for it.
    pub(super) fn note_session(&mut self) {
        self.keep_session();
        self.follow_ending();
    }

    /// The view changes what a tab shows by itself, which no action and no wake tells: that is
    /// looked at once the pause is over that begins here, however often it changes meanwhile. The
    /// view calls this before it draws.
    pub fn note_views(&mut self) {
        if std::mem::take(&mut self.firestore.handed_out)
            && self.session.due.is_none()
            && self.keeps_session()
            && !self.is_removing_session()
        {
            self.pause_session();
        }
    }

    /// The view has taken in what [`Front::follow`] looked at already, and the user changed
    /// nothing in doing so.
    pub const fn views_followed(&mut self) {
        self.firestore.handed_out = false;
    }

    fn keep_session(&mut self) {
        if let Some(saving) = &mut self.session.saving
            && let Some(result) = ended(saving)
        {
            self.session.saving = None;
            self.data.set_saves_tabs(&self.engine, false);
            match result {
                Ok(_) => self.session.refused = 0,
                Err(error) if error.code() == SESSION_UNREADABLE => {
                    self.session.phase = Phase::Unreadable;
                }
                // It is sent again after the next pause, a few times, and then with the next
                // change.
                Err(_) => self.session.refused = self.session.refused.saturating_add(1),
            }
        }
        if !self.keeps_session() {
            self.session.due = None;
            return;
        }
        if self.is_removing_session() {
            return;
        }
        let waited = self.session.due.is_some();
        let over = waited && self.is_pause_over();
        // A run that says which entry it became wakes the interface, and that is a change.
        let _ = self
            .firestore
            .note_details(&mut self.workspace, &self.connections);
        let changed = self.is_session_changed();
        if over {
            self.session.due = None;
            if changed {
                self.save_session();
            }
        } else if !waited && changed {
            self.pause_session();
        }
    }

    fn is_session_changed(&self) -> bool {
        if (1..SESSION_TRIES).contains(&self.session.refused) {
            return true;
        }
        match &self.session.kept {
            // That nothing is open is not worth a record where there is none.
            Some(_) if self.session.cleared && self.workspace.is_empty() => false,
            Some(kept) => *kept != self.workspace.session(),
            None => !self.workspace.is_empty(),
        }
    }

    fn pause_session(&mut self) {
        self.session.wait = Wait::Begins(SESSION_PAUSE);
        self.session.due = Some(self.clock.now_utc().saturating_add(SESSION_PAUSE));
        // The time begins now.
        let _ = self.is_pause_over();
    }

    fn save_session(&mut self) {
        let session = self.workspace.session();
        let params = SaveParams {
            session: session_written(&session),
        };
        self.session.saving = Some(self.engine.call::<saved::Save>(params));
        self.data.set_saves_tabs(&self.engine, true);
        if self.session.kept.as_ref() != Some(&session) {
            // Something else is tried as often again.
            self.session.refused = 0;
        }
        self.session.kept = Some(session);
        self.session.cleared = false;
    }

    /// The user asks to close the app, or stays: the time to wait for a run is whole again.
    pub(super) fn closes_anew(&mut self) {
        self.session.closing = None;
    }

    /// The app closes: what changed is saved without waiting for its time, and what was refused is
    /// sent again. Whether the app waits for that. On the web nothing is written once the page is
    /// being left (LOC-069).
    pub(super) fn save_session_last(&mut self) -> bool {
        let desktop = self.platform == firecraft_ports::PlatformKind::Desktop;
        if !desktop || !self.keeps_session() {
            return false;
        }
        if self.session.saving.is_some() || self.is_removing_session() {
            return true;
        }
        let expected = self
            .firestore
            .note_details(&mut self.workspace, &self.connections);
        if expected {
            // A query that ran just now is saved with its entry of the history, or without it
            // when that takes too long.
            let closing = &mut self.session.closing;
            let wait = closing.get_or_insert(Wait::Begins(LAST_RUN_WAIT));
            let timing = Timing {
                clock: &self.clock,
                spawner: &self.spawner,
                wake: &self.wake,
            };
            if !wait.is_over(timing) {
                return true;
            }
        }
        let changed = self.is_session_changed();
        if changed {
            self.save_session();
        }
        changed
    }
}
