//! A tab type for the tests of the workspace: a "note" of a connection, at a path, that loads
//! at once, holds results once loaded, and can hold an unsaved edit and save it, as the tab types
//! of later packages will. What each of its contents did is written to a shared log.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::Rc;

use egui::Ui;
use firecraft_ui::app::workspace::model::{Detail, KindId, Place, Visit};
use firecraft_ui::app::workspace::{Names, Saving, TabAction, TabContent, TabCx, TabType};
use firecraft_ui::icons::Icon;

/// The kind of the test tab type.
pub const NOTE: KindId = KindId::fixed("test.note");

/// The key of its one action of its own.
pub const MARK_ACTION: u32 = 7;

/// What the notes did, and what the test asks of them.
#[derive(Default)]
pub struct Log {
    /// The paths loaded, in order.
    pub loads: Vec<String>,
    /// The paths whose results were cleared.
    pub cleared: Vec<String>,
    /// The paths that hold an edit not saved: set by a test or by **Edit** in the note.
    pub unsaved: BTreeSet<String>,
    /// The paths saved, and those discarded.
    pub saved: Vec<String>,
    pub discarded: Vec<String>,
    /// Whether saving goes on until a test lets it end, and whether it fails.
    pub slow_save: bool,
    pub failing_save: bool,
    /// The paths whose own action was performed.
    pub actions: Vec<String>,
}

pub type Shared = Rc<RefCell<Log>>;

/// The type: it is registered once with [`firecraft_ui::app::App::with_tab_type`].
pub struct NoteType(pub Shared);

/// The place of the note `path` of the connection `connection`.
pub fn note(connection: &str, path: &str) -> Visit {
    Visit::at(Place {
        kind: NOTE,
        connection: connection.to_owned(),
        database: Some(String::from("(default)")),
        service: Some(String::from("notes")),
        path: Some(path.to_owned()),
    })
}

impl TabType for NoteType {
    fn kind(&self) -> KindId {
        NOTE
    }

    fn icon(&self) -> Icon {
        Icon::File
    }

    fn name(&self) -> String {
        String::from("Note")
    }

    fn title(&self, visit: &Visit, _names: &Names<'_>) -> String {
        visit.place.path.clone().unwrap_or_default()
    }

    fn load_request(&self, visit: &Visit) -> Option<String> {
        Some(format!(
            "the note {}",
            visit.place.path.clone().unwrap_or_default()
        ))
    }

    fn content(&self, visit: &Visit) -> Box<dyn TabContent> {
        Box::new(NoteContent {
            log: Rc::clone(&self.0),
            path: visit.place.path.clone().unwrap_or_default(),
            loaded: false,
            detail: visit.detail.clone(),
            saving: false,
        })
    }
}

struct NoteContent {
    log: Shared,
    path: String,
    loaded: bool,
    detail: Detail,
    saving: bool,
}

impl TabContent for NoteContent {
    fn load(&mut self, _cx: &mut TabCx<'_>) {
        self.loaded = true;
        self.log.borrow_mut().loads.push(self.path.clone());
    }

    fn show(&mut self, ui: &mut Ui, cx: &mut TabCx<'_>) {
        let path = self.path.clone();
        cx.page(ui, |ui, _| {
            ui.label(format!("Contents of {path}"));
            if ui.button("Edit").clicked() {
                self.log.borrow_mut().unsaved.insert(path.clone());
            }
        });
    }

    fn toolbar(&mut self, ui: &mut Ui, _cx: &mut TabCx<'_>) {
        let _ = ui.button("Note settings");
    }

    fn actions(&self) -> Vec<TabAction> {
        vec![TabAction {
            key: MARK_ACTION,
            title: String::from("Mark note"),
            disabled: None,
        }]
    }

    fn perform(&mut self, key: u32, _cx: &mut TabCx<'_>) {
        if key == MARK_ACTION {
            self.log.borrow_mut().actions.push(self.path.clone());
        }
    }

    fn detail(&self) -> Detail {
        self.detail.clone()
    }

    fn has_results(&self) -> bool {
        self.loaded
    }

    fn clear(&mut self) {
        self.loaded = false;
        self.log.borrow_mut().cleared.push(self.path.clone());
    }

    fn unsaved(&self) -> Vec<String> {
        if self.log.borrow().unsaved.contains(&self.path) {
            vec![self.path.clone()]
        } else {
            Vec::new()
        }
    }

    fn save(&mut self, _cx: &mut TabCx<'_>) {
        self.saving = true;
    }

    fn saving(&self) -> Saving {
        let mut log = self.log.borrow_mut();
        if !self.saving {
            return Saving::Done;
        }
        if log.failing_save {
            return Saving::Failed(String::from("the store refused it"));
        }
        if log.slow_save {
            return Saving::Running;
        }
        if log.unsaved.remove(&self.path) {
            log.saved.push(self.path.clone());
        }
        Saving::Done
    }

    fn discard(&mut self) {
        let mut log = self.log.borrow_mut();
        log.unsaved.remove(&self.path);
        log.discarded.push(self.path.clone());
    }
}
