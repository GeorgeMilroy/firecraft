//! The open panes and tabs from one start of the app to the next (UX-024): read once when the
//! saved data is open, and saved when they changed, at most once a second.
//!
//! A restored tab reads nothing. What the record holds may be damaged, or of a build or a
//! connection that is not there: it is bounded here, and shown as text only.

use std::time::Duration;

use firecraft_engine::commands::data::DataFamily;
use firecraft_engine::commands::view_state::{Service, ViewState};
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
    RATIO_WHOLE, RESTORED_TABS, RESTORED_TEXT, SESSION_PAUSE, SPLIT_RATIO, TITLE_CHARACTERS,
};
use crate::wire;

/// What is known of the saved session.
#[derive(Default)]
enum Phase {
    /// It was not asked for yet.
    #[default]
    Unread,
    Reading(Invocation<GetOutput>),
    /// What is open may be saved.
    Open,
    /// The record cannot be read, and stays as it is until the user deletes it.
    Unreadable,
}

/// See the module documentation.
#[derive(Default)]
pub struct Keeper {
    phase: Phase,
    /// What was sent last.
    kept: Option<Session>,
    /// The user cleared what was saved, and nothing was saved since.
    cleared: bool,
    wait: Wait,
    /// When the pause before the next save is over.
    due: Option<UtcTime>,
    saving: Option<Invocation<SaveOutput>>,
    /// The app closes once that was saved.
    closing: bool,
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
        matches!(self.phase, Phase::Unreadable).then(|| {
            tr!(
                "The tabs of last time could not be read, and none are saved now (code {code}). \
                 To have tabs saved again, clear the open tabs and panes under Settings, Data.",
                code = SESSION_UNREADABLE.as_str()
            )
        })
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

/// Whether `text` is short enough to be what this app wrote.
fn bounded(text: &str) -> bool {
    text.len() <= RESTORED_TEXT
}

/// A tab of the record as the workspace takes it, or none when it cannot be one.
fn tab_read(tab: saved::Tab) -> Option<SessionTab> {
    let texts = [
        Some(&tab.connection),
        tab.database.as_ref(),
        Some(&tab.tab_type),
        Some(&tab.path),
    ];
    if !texts.into_iter().flatten().all(|text| bounded(text)) {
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
        view: tab.view.map(view_joined),
        saved_view: tab.saved_view,
        title: tab.title.map(|title| {
            let title = title.chars();
            title.take(TITLE_CHARACTERS).collect()
        }),
        pinned: tab.pinned,
    })
}

/// The parts of the record. The engine refuses a tree that is deeper than four panes make, so the
/// way down is short.
fn layout_read(panes: Panes, room: &mut usize) -> SessionLayout {
    match panes {
        Panes::Pane { tabs } => {
            let tabs: Vec<_> = tabs.into_iter().filter_map(tab_read).take(*room).collect();
            *room = room.saturating_sub(tabs.len());
            SessionLayout::Pane(tabs)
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
            first: Box::new(layout_read(*first, room)),
            second: Box::new(layout_read(*second, room)),
        },
    }
}

fn session_read(view: SessionView) -> Session {
    let mut room = RESTORED_TABS;
    let at = |place: u32| usize::try_from(place).unwrap_or(usize::MAX);
    Session {
        layout: layout_read(view.panes, &mut room),
        focused: view.focused.map(|focused| SessionFocus {
            pane: at(focused.pane),
            tab: at(focused.tab),
        }),
    }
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

fn layout_written(layout: &SessionLayout) -> Panes {
    match layout {
        SessionLayout::Pane(tabs) => Panes::Pane {
            tabs: tabs.iter().map(tab_written).collect(),
        },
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
            first: Box::new(layout_written(first)),
            second: Box::new(layout_written(second)),
        },
    }
}

fn session_written(session: &Session) -> SessionView {
    let at = |place: usize| u32::try_from(place).unwrap_or(u32::MAX);
    SessionView {
        panes: layout_written(&session.layout),
        focused: session.focused.map(|focused| Focused {
            pane: at(focused.pane),
            tab: at(focused.tab),
        }),
    }
}

impl Front {
    /// Reads the session once the saved data is open, restores it, and saves what changed since.
    pub(super) fn follow_session(&mut self, state: &StoreState, changes: &Changes) {
        let family = DataFamily::WorkspaceSession;
        if changes.erased || changes.cleared.contains(family.id().as_str()) {
            // The record that could not be read is gone with it.
            if matches!(self.session.phase, Phase::Unreadable) {
                self.session.phase = Phase::Open;
            }
            // What was cleared stays so until the tabs change.
            self.session.kept = Some(self.workspace.session());
            self.session.cleared = true;
        }
        let opened = matches!(
            state,
            StoreState::Ready { .. } | StoreState::ReadOnly { .. }
        );
        // A tab is restored with the connection that it is of.
        let listed = matches!(self.connections.load(), Some(Load::Ready(_)));
        match &mut self.session.phase {
            Phase::Unread if opened && listed => {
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
                        // The state of the saved data says why.
                        Err(_) => self.session.phase = Phase::Unread,
                    }
                }
            }
            _ => {}
        }
        self.note_session();
    }

    /// Puts the saved tabs in place, unless the user opened one meanwhile.
    fn restore(&mut self, view: SessionView) {
        if !self.workspace.is_empty() {
            return;
        }
        let session = session_read(view);
        let Ok(mut restored) = Workspace::from_session(&session, &self.workspace) else {
            self.session.phase = Phase::Unreadable;
            return;
        };
        let known = |id: &str| self.connections.get(id).is_some();
        let gone: Vec<String> = restored
            .tabs()
            .iter()
            .map(|tab| tab.visit().place.connection.clone())
            .filter(|id| !known(id))
            .collect();
        for id in gone {
            let _ = restored.remove_connection(&id);
        }
        if restored.is_empty() {
            return;
        }
        self.workspace = restored;
        self.firestore
            .restore(&self.engine, &self.workspace, &self.connections);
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

    /// Whether what is open can be saved now.
    fn keeps_session(&self) -> bool {
        matches!(self.session.phase, Phase::Open) && matches!(self.state, StoreState::Ready { .. })
    }

    /// Saves the open tabs when they changed, once the pause that then begins is over.
    pub(super) fn note_session(&mut self) {
        if !self.keeps_session() {
            self.session.due = None;
            return;
        }
        if let Some(saving) = &mut self.session.saving
            && let Some(result) = ended(saving)
        {
            self.session.saving = None;
            // What was not saved is sent again with the next change.
            if result.is_err_and(|error| error.code() == SESSION_UNREADABLE) {
                self.session.phase = Phase::Unreadable;
                return;
            }
        }
        let waited = self.session.due.is_some();
        let over = waited
            && self.session.wait.is_over(Timing {
                clock: &self.clock,
                spawner: &self.spawner,
                wake: &self.wake,
            });
        let looks = self
            .firestore
            .note_details(&self.engine, &mut self.workspace, over);
        let changed = self.is_session_changed();
        if over {
            self.session.due = None;
            if changed {
                self.save_session();
            }
            // A run may still be on its way into the history.
            if looks {
                self.pause_session();
            }
        } else if !waited && (changed || looks) {
            self.pause_session();
        }
    }

    fn is_session_changed(&self) -> bool {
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
        let _ = self.session.wait.is_over(Timing {
            clock: &self.clock,
            spawner: &self.spawner,
            wake: &self.wake,
        });
    }

    fn save_session(&mut self) {
        let session = self.workspace.session();
        let params = SaveParams {
            session: session_written(&session),
        };
        self.session.saving = Some(self.engine.call::<saved::Save>(params));
        self.session.kept = Some(session);
        self.session.cleared = false;
    }

    /// The app closes: what changed is saved without waiting for its time. Whether the app waits
    /// for that; asked a second time it does not. On the web nothing is written once the page is
    /// being left (LOC-069).
    pub(super) fn save_session_last(&mut self) -> bool {
        let desktop = self.platform == firecraft_ports::PlatformKind::Desktop;
        if !desktop || !self.keeps_session() || self.session.closing {
            return false;
        }
        let _ = self
            .firestore
            .note_details(&self.engine, &mut self.workspace, false);
        if self.is_session_changed() {
            self.save_session();
        }
        self.session.closing = self.session.saving.is_some();
        self.session.closing
    }

    /// Whether the app waited for the tabs to be saved before it closes, and that is over.
    pub(super) fn is_session_closed(&self) -> bool {
        self.session.closing && self.session.saving.is_none()
    }
}
