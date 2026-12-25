//! The saved views of the collections that tabs show (UX-213): how a view looked, under a name,
//! for a resource pattern. They are read and written through the engine alone (UX-359), and none
//! of it asks a server.
//!
//! The values of a view's local filter are kept with the connection and the database that they
//! were saved on, and the engine gives them back on no other. Names and filters are the user's:
//! no `Debug` form shows them (SEC-091).

use std::collections::{HashMap, HashSet};

use firecraft_engine::commands::data_views::{
    Delete, DeleteOutput, DeleteParams, FilterValues, List, ListOutput, ListParams,
    MAX_NAME_CHARACTERS, NAME_EXISTS, NAME_INVALID, NOT_FOUND, Save, SaveOutput, SaveParams,
    SavedViewShown,
};
use firecraft_engine::commands::view_state::{Service, VIEW_TOO_LARGE, ViewState};
use firecraft_engine::{
    Changes, Given, Invocation, Invoker, LeadsTo, STORE_UNAVAILABLE, StoreState,
};
use firecraft_i18n::tr;
use firecraft_model::Error;

use super::spot::Spot;
use crate::app::confirming::overtaken;
use crate::app::data::{Statement, failure, statement_by};
use crate::app::following::ended;
use crate::app::view::{Load, report};
use crate::app::workspace::model::TabId;
use crate::wire;

/// What the user asks of the saved views, in the tab that shows the collection.
#[derive(Clone, PartialEq, Eq)]
pub enum ViewDeed {
    /// Shows the tab as the view with this name was saved.
    Apply(TabId, String),
    /// Shows the tab without a saved view, with the layout that its pattern has remembered.
    Leave(TabId),
    /// Saves how the tab looks under this name, over the view that has it with `replace`.
    Save {
        tab: TabId,
        name: String,
        replace: bool,
    },
    Rename {
        tab: TabId,
        from: String,
        to: String,
    },
    /// Has new views of the pattern open with this one, or not any more (UX-101).
    Default {
        tab: TabId,
        name: String,
        on: bool,
    },
    /// Asks before a view is deleted.
    AskDelete(TabId, String),
    /// Deletes what was asked about, or does not.
    Delete(bool),
    ReadAgain,
}

/// The names are the user's (SEC-091).
impl std::fmt::Debug for ViewDeed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Apply(..) => wire!("apply"),
            Self::Leave(_) => wire!("leave"),
            Self::Save { .. } => wire!("save"),
            Self::Rename { .. } => wire!("rename"),
            Self::Default { .. } => wire!("default"),
            Self::AskDelete(..) => wire!("ask_delete"),
            Self::Delete(_) => wire!("delete"),
            Self::ReadAgain => wire!("read_again"),
        })
    }
}

/// What the views are listed for: a resource pattern, and the connection and the database whose
/// filter values they come with.
#[derive(Clone, PartialEq, Eq, Hash)]
pub(super) struct Of {
    pub pattern: String,
    pub connection: String,
    pub database: String,
}

impl Of {
    pub(super) fn new(pattern: String, spot: &Spot) -> Self {
        Self {
            pattern,
            connection: spot.connection.clone(),
            database: spot.database.clone(),
        }
    }
}

/// The saved views of one pattern, by name.
#[derive(Default)]
pub struct SavedViews {
    pub views: Vec<SavedViewShown>,
    /// How many saved views, of any pattern, cannot be read.
    pub unreadable: u64,
    pub session_only: bool,
}

#[derive(Default)]
struct Held {
    load: Option<Load<SavedViews>>,
    reading: Option<Invocation<ListOutput>>,
    read: bool,
}

/// Why what the user asked for last was not done, until something else is asked.
pub struct Refused {
    pub deed: ViewDeed,
    pub message: String,
    /// Another view has the name, and may be replaced.
    pub taken: bool,
}

/// The question before a view is deleted.
pub struct Removing {
    pub tab: TabId,
    pub name: String,
    pub statement: Load<Statement>,
    of: Of,
    waits: Option<Invocation<DeleteOutput>>,
}

/// What a tab is to take over.
pub(super) enum News {
    /// What `tab` shows was saved under this name.
    Saved(TabId, Of, String),
    Renamed {
        pattern: String,
        from: String,
        to: String,
    },
}

/// See the module documentation.
#[derive(Default)]
pub struct Views {
    of: HashMap<Of, Held>,
    sending: Option<(ViewDeed, Of, Invocation<SaveOutput>)>,
    deleting: Option<Invocation<DeleteOutput>>,
    pub removing: Option<Removing>,
    pub refused: Option<Refused>,
    /// What was done, or could not be, to be said once.
    pub said: Vec<Result<String, String>>,
}

/// Counts only (SEC-091).
impl std::fmt::Debug for Views {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct(wire!("views"))
            .field(wire!("of"), &self.of.len())
            .finish_non_exhaustive()
    }
}

impl Views {
    /// Whether something is on its way to the engine.
    #[must_use]
    pub const fn is_sending(&self) -> bool {
        self.sending.is_some() || self.deleting.is_some()
    }

    pub(super) fn get(&self, of: &Of) -> Option<&Load<SavedViews>> {
        self.of.get(of)?.load.as_ref()
    }

    /// The view named `name`, as it is saved.
    pub(super) fn named(&self, of: &Of, name: &str) -> Option<&SavedViewShown> {
        let Load::Ready(saved) = self.get(of)? else {
            return None;
        };
        saved.views.iter().find(|view| view.name == name)
    }

    pub(super) fn read_again(&mut self) {
        self.of.values_mut().for_each(|held| held.read = false);
    }

    /// Reads the views of what is `used` and was not read, or may have changed since.
    pub(super) fn read(&mut self, engine: &Invoker, state: &StoreState, used: HashSet<Of>) {
        if matches!(state, StoreState::Closed) {
            self.of.clear();
            return;
        }
        self.of.retain(|of, _| used.contains(of));
        for of in used {
            self.of.entry(of).or_default();
        }
        for (of, held) in &mut self.of {
            if !held.read {
                held.read = true;
                held.reading = Some(engine.call::<List>(ListParams {
                    service: Service::Firestore,
                    pattern: of.pattern.clone(),
                    connection: Some(of.connection.clone()),
                    database: Some(of.database.clone()),
                }));
            }
            let Some(result) = held.reading.as_mut().and_then(ended) else {
                continue;
            };
            held.reading = None;
            held.load = match result {
                Ok(output) => Some(Load::Ready(SavedViews {
                    views: output.views,
                    unreadable: output.unreadable,
                    session_only: output.session_only,
                })),
                Err(error) if error.code() == STORE_UNAVAILABLE => None,
                Err(error) => {
                    let what = tr!("The saved views could not be read.");
                    Some(Load::Failed(report(&error, &what)))
                }
            };
        }
    }

    /// Takes in what the engine did.
    pub(super) fn follow(
        &mut self,
        engine: &Invoker,
        (state, changes): (&StoreState, &Changes),
        used: HashSet<Of>,
    ) -> Vec<News> {
        let connections = &changes.connections;
        if changes.store
            || changes.erased
            || !changes.cleared.is_empty()
            || connections.reloaded
            || !connections.went.is_empty()
        {
            self.read_again();
        }
        self.follow_deletion();
        let news = self.follow_save();
        // What was just changed is read again at once: nothing else may wake the interface.
        self.read(engine, state, used);
        news
    }

    // ----- saving -------------------------------------------------------------------------------

    /// Sends `params`, prepared from what was read where `place` says.
    fn send(
        &mut self,
        engine: &Invoker,
        deed: ViewDeed,
        of: Of,
        params: SaveParams,
        place: Option<LeadsTo>,
    ) {
        if self.is_sending() {
            return;
        }
        self.refused = None;
        let given = Given::default();
        let given = match place {
            Some(place) => given.prepared_for(place),
            None => given,
        };
        let running = engine.call_confirming::<Save>(params, given);
        self.sending = Some((deed, of, running));
    }

    /// Saves `view` under the name in `deed`, with the values of its filter apart: they are of the
    /// connection's data, which was read where `place` says.
    pub(super) fn save(
        &mut self,
        engine: &Invoker,
        of: Of,
        deed: ViewDeed,
        (view, values): (ViewState, Option<String>),
        place: Option<LeadsTo>,
    ) {
        let ViewDeed::Save { name, replace, .. } = &deed else {
            return;
        };
        let params = SaveParams {
            name: name.clone(),
            view: Some(view),
            filter_values: values.map(|values| FilterValues {
                connection: of.connection.clone(),
                database: of.database.clone(),
                values,
            }),
            replace: *replace,
            ..unchanged(&of)
        };
        self.send(engine, deed, of, params, place);
    }

    /// Renames a view, or has it be the default or not.
    pub(super) fn change(&mut self, engine: &Invoker, of: Of, deed: ViewDeed) {
        let params = match &deed {
            ViewDeed::Rename { from, to, .. } => SaveParams {
                name: from.clone(),
                rename_to: Some(to.clone()),
                ..unchanged(&of)
            },
            ViewDeed::Default { name, on, .. } => SaveParams {
                name: name.clone(),
                default: Some(*on),
                ..unchanged(&of)
            },
            _ => return,
        };
        self.send(engine, deed, of, params, None);
    }

    /// Says that `deed` cannot be done, and why.
    pub(super) fn refuse(&mut self, deed: ViewDeed, message: String) {
        self.refused = Some(Refused {
            deed,
            message,
            taken: false,
        });
    }

    fn follow_save(&mut self) -> Vec<News> {
        let result = self.sending.as_mut().and_then(|(.., it)| ended(it));
        let Some((result, (deed, of, _))) = result.zip(self.sending.take_if(|_| true)) else {
            return Vec::new();
        };
        self.read_again();
        let saved = match result {
            Ok(saved) => saved,
            Err(error) => {
                let code = error.code();
                // Only what is saved anew asks to take the place of another (UX-213).
                let taken = code == NAME_EXISTS && matches!(deed, ViewDeed::Save { .. });
                self.refused = Some(Refused {
                    message: refusal(&error),
                    taken,
                    deed,
                });
                return Vec::new();
            }
        };
        let news = match deed {
            ViewDeed::Save { tab, .. } => {
                let said = if saved.replaced {
                    tr!("The saved view was replaced.")
                } else {
                    tr!("The view was saved.")
                };
                self.said.push(Ok(said));
                Some(News::Saved(tab, of, saved.name))
            }
            ViewDeed::Rename { from, .. } => {
                self.said.push(Ok(tr!("The saved view was renamed.")));
                Some(News::Renamed {
                    pattern: of.pattern,
                    from,
                    to: saved.name,
                })
            }
            _ => None,
        };
        news.into_iter().collect()
    }

    // ----- deleting -----------------------------------------------------------------------------

    /// Asks before the view `name` is deleted.
    pub(super) fn ask_delete(&mut self, engine: &Invoker, tab: TabId, of: Of, name: String) {
        let waits = engine.call_confirming::<Delete>(which(&of, &name), Vec::new());
        self.refused = None;
        self.removing = Some(Removing {
            tab,
            name,
            statement: Load::Loading,
            of,
            waits: Some(waits),
        });
    }

    /// The user confirmed what was asked.
    pub(super) fn confirm_delete(&mut self, engine: &Invoker) {
        if let Some(removing) = &self.removing
            && let Load::Ready(statement) = &removing.statement
            && !self.is_sending()
        {
            let params = which(&removing.of, &removing.name);
            self.deleting = Some(engine.call_confirming::<Delete>(params, statement.given()));
            self.removing = None;
        }
    }

    fn follow_deletion(&mut self) {
        if let Some(removing) = &mut self.removing
            && let Some(result) = removing.waits.as_mut().and_then(ended)
        {
            removing.waits = None;
            let name = removing.name.clone();
            removing.statement = statement_by(result, |error| Statement::with(error, name));
        }
        if let Some(result) = self.deleting.as_mut().and_then(ended) {
            self.deleting = None;
            self.read_again();
            self.said.push(match result {
                Ok(_) => Ok(tr!("The saved view was deleted.")),
                Err(error) => Err(refusal(&error)),
            });
        }
    }
}

/// A change of a view of `of` that changes nothing yet.
fn unchanged(of: &Of) -> SaveParams {
    SaveParams {
        service: Service::Firestore,
        pattern: of.pattern.clone(),
        name: String::new(),
        view: None,
        filter_values: None,
        rename_to: None,
        default: None,
        replace: false,
    }
}

fn which(of: &Of, name: &str) -> DeleteParams {
    DeleteParams {
        service: Service::Firestore,
        pattern: of.pattern.clone(),
        name: name.to_owned(),
    }
}

/// Why the engine refused, in words.
fn refusal(error: &Error) -> String {
    let code = error.code();
    if code == NAME_EXISTS {
        tr!("A saved view of this collection path has this name.")
    } else if code == NAME_INVALID {
        tr!(
            "Enter a name of at most {limit} characters.",
            limit = MAX_NAME_CHARACTERS.to_string()
        )
    } else if code == NOT_FOUND {
        tr!("This view is not saved any more.")
    } else if code == VIEW_TOO_LARGE {
        tr!(
            "This view is too large to be saved: its columns, or the values of its filter, take \
             more than 64 KiB."
        )
    } else {
        // The connection leads elsewhere: its values are not saved for what took its place.
        overtaken(error).unwrap_or_else(|| failure(error).message)
    }
}
