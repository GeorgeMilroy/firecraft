//! The open tabs from one start to the next.

#[cfg(test)]
mod restored_tabs {
    use firecraft_engine::commands::connections::{Remove, RemoveParams};
    use firecraft_engine::commands::data::DataFamily;
    use firecraft_engine::commands::view_state::Service;
    use firecraft_engine::commands::view_state::ViewState;
    use firecraft_engine::commands::workspace_session::{
        Focused, Get, GetParams, Panes, Save, SaveParams, SessionView, Tab,
    };
    use firecraft_engine::{Caller, StoreState};
    use firecraft_ports::Table;
    use firecraft_ports::fakes::{FakeKvStore, block_on};
    use firecraft_testkit::covers;

    use firecraft_model::firestore::FieldPath;
    use firecraft_model::firestore::query::FieldOperator;

    use super::super::{Action, DataView, LayoutClass, Mood, Reading, Rig};
    use crate::app::front::firestore::columns::Arrange;
    use crate::app::front::firestore::query::form::{Form, Operator};
    use crate::app::front::firestore::query::local::LocalFilter;
    use crate::app::front::firestore::remember::{Returned, VIEWS_READ};
    use crate::app::front::firestore::spot::Spot;
    use crate::app::front::leaving::Leave;
    use crate::app::shell::Destination;
    use crate::app::view::Load;
    use crate::app::workspace::model::{Direction, TabId};
    use crate::data_views::editors::Draft;
    use crate::data_views::layout::ColumnKey;
    use crate::tokens::data::COLUMN_MAX;
    use crate::tokens::workspace::{
        LAST_RUN_WAIT, RESTORED_SEGMENTS, RESTORED_TABS, RESTORED_TEXT, SESSION_PAUSE,
        SESSION_TRIES, TITLE_CHARACTERS,
    };

    const EQUAL: Operator = Operator::Compares(FieldOperator::Equal);

    fn tab(connection: &str, tab_type: &str, path: &str) -> Tab {
        Tab {
            connection: connection.to_owned(),
            database: Some(String::from("(default)")),
            service: Service::Firestore,
            tab_type: tab_type.to_owned(),
            path: path.to_owned(),
            page_size: None,
            query: None,
            view: None,
            saved_view: None,
            title: None,
            pinned: false,
        }
    }

    impl Rig {
        fn session(&self) -> Option<SessionView> {
            self.call::<Get>(GetParams {}).session
        }

        fn saves(&self, panes: Panes, focused: Option<Focused>) {
            let session = SessionView { panes, focused };
            let _ = self.call::<Save>(SaveParams { session });
        }

        fn orders_tab(&self) -> TabId {
            let tabs = self.front.workspace.tabs().into_iter();
            let mut tabs = tabs.filter(|tab| tab.visit().place.path.as_deref() == Some("orders"));
            tabs.next().unwrap().id()
        }

        /// What was saved of the tabs, in order.
        fn saved_tabs(&self) -> Vec<Tab> {
            match self.session().unwrap().panes {
                Panes::Pane { tabs } => tabs,
                Panes::Split { .. } => panic!("there are two panes"),
            }
        }

        /// The app started again, as far as its tabs are there and their queries are not.
        fn begins_again(&self) -> Self {
            let mut rig = Self::over(self.network.clone(), self.kv.clone(), self.keys.clone());
            rig.connection.clone_from(&self.connection);
            rig.forget();
            for _ in 0..50 {
                if !rig.front.workspace.is_empty() {
                    break;
                }
                rig.wakes();
            }
            assert_eq!(rig.returned(), Some(Returned::Reading));
            rig
        }

        /// Asks for a new tab, which is not saved yet, and then to close the app.
        fn closes_with_a_new_tab(&mut self) {
            self.settle();
            let new = Action::NewTabAt(self.root());
            self.front.perform(new, LayoutClass::Expanded);
            // The first change is only noted once the pause begins.
            assert!(!self.front.may_quit(), "the tabs are not saved");
            assert!(self.front.leaving().is_none(), "nothing is unsaved yet");
        }

        fn refuses_saves(&self, count: u8) {
            for _ in 0..count {
                let error = firecraft_model::Error::new(
                    firecraft_model::Category::Internal,
                    firecraft_model::error_code!("test.disk_full"),
                );
                self.kv.faults().fail_next(FakeKvStore::WRITE, error);
            }
        }

        fn returned(&self) -> Option<Returned> {
            let spot = self.root().at("orders");
            self.front.firestore.returned(self.orders_tab(), &spot)
        }
    }

    #[test]
    fn are_where_they_were_and_read_nothing_before_they_are_loaded() {
        covers!("UX-024", "UX-307");
        let (mut rig, tab) = Rig::with_paid_orders();
        rig.act(Action::RenameTab(tab));
        rig.front.rename_tab("Paid");
        rig.act(Action::PinTab(tab));
        rig.act(Action::Split(tab, Direction::Below));
        let _ = rig.open("orders/o01");
        let split = rig
            .front
            .workspace
            .arrange(rig.front.workspace_area())
            .splitters[0]
            .split;
        rig.front.set_split(split, 0.25);
        rig.settle();

        let mut again = rig.started_again();
        let workspace = &again.front.workspace;
        assert_eq!(again.asked(), Vec::<String>::new());
        assert_eq!(again.front.destination, Destination::Overview);
        assert_eq!(again.front.active().unwrap().id, rig.connection);
        assert_eq!(workspace.session(), rig.front.workspace.session());
        assert!(workspace.tabs().iter().all(|tab| !tab.loaded()));
        assert!(workspace.closed().is_empty());
        let tab = again.orders_tab();
        assert_eq!(again.front.tab_title(tab), "Paid");
        assert!(workspace.tab(tab).unwrap().pinned());
        assert_eq!(again.returned(), None);
        again.loads_paid_orders(tab);
        // What was restored is not saved again as something else.
        assert_eq!(again.session(), rig.session());
    }

    #[test]
    fn say_when_their_query_is_not_as_it_was_left() {
        covers!("UX-024");
        let (mut rig, tab) = Rig::with_paid_orders();
        rig.change(tab, |form| form.limit = String::from("3"));
        rig.settle();
        let mut again = rig.started_again();
        assert_eq!(again.returned(), Some(Returned::AsRun));
        let orders = again.orders_tab();
        again.loads_paid_orders(orders);
        assert_eq!(again.returned(), None);

        // It was cleared from the history.
        rig.clear_history();
        let mut again = rig.started_again();
        assert_eq!(again.returned(), Some(Returned::Gone));
        let orders = again.orders_tab();
        again.read(Reading::Load(orders));
        assert_eq!(again.ids(orders).len(), 20);

        // It was written and never run.
        rig.collection(tab).clear_query();
        rig.read(Reading::Run(tab));
        rig.change(tab, |form| form.limit = String::from("3"));
        rig.settle();
        let again = rig.started_again();
        assert_eq!(again.returned(), Some(Returned::NeverRun));
    }

    /// The orders whose status is asked for when the query runs, with the text of its declaration.
    fn orders_asking(name: &str) -> String {
        serde_json::json!({
            "firecraft": "query", "formatVersion": 1, "parent": "",
            "parameters": [{"name": name, "type": "stringValue", "whenEmpty": "error"}],
            "structuredQuery": {
                "from": [{"collectionId": "orders"}],
                "where": {"fieldFilter": {"field": {"fieldPath": "status"}, "op": "EQUAL",
                                          "value": {"$parameter": name}}},
            },
        })
        .to_string()
    }

    impl Rig {
        /// Runs what is written in `tab`, and gives `answer` when it is asked. Nothing has gone
        /// on when this returns.
        fn begins_to_run(&mut self, tab: TabId, answer: Option<&str>) {
            self.ask(Reading::Run(tab));
            if let Some(answer) = answer {
                let asking = self.front.firestore.asking.as_mut().unwrap();
                asking.set(0, Draft::String(answer.to_owned()));
                self.ask(Reading::Settle(true));
            }
        }

        /// The user closes the app, which is waited for without any time passing.
        fn closes(&mut self) {
            if self.front.may_quit() {
                return;
            }
            for _ in 0..100 {
                if self.front.quits() {
                    return;
                }
                self.wakes();
            }
            panic!("it does not close");
        }

        /// How many orders each tab of them reads once it is loaded, with what it said before.
        fn loads_orders(&mut self) -> Vec<(Option<Returned>, usize)> {
            let tabs = self.front.workspace.tabs().into_iter();
            let tabs = tabs.filter(|tab| tab.visit().place.path.as_deref() == Some("orders"));
            let tabs: Vec<TabId> = tabs.map(|tab| tab.id()).collect();
            let spot = self.root().at("orders");
            assert_eq!(self.asked(), Vec::<String>::new());
            let load = |tab| {
                self.act(Action::ShowTab(tab));
                let said = self.front.firestore.returned(tab, &spot);
                self.read(Reading::Load(tab));
                (said, self.ids(tab).len())
            };
            tabs.into_iter().map(load).collect()
        }
    }

    #[test]
    fn come_back_with_the_query_that_ran_however_soon_the_app_closes() {
        covers!("UX-024", "FS-055");
        for wakes in [0, 1, 2, 3, 5, 12] {
            let (mut rig, tab) = Rig::with_paid_orders();
            let three = |form: &mut Form| form.limit = String::from("3");
            rig.change(tab, three);
            rig.begins_to_run(tab, None);
            for _ in 0..wakes {
                rig.wakes();
            }
            rig.closes();
            let mut again = rig.started_again();
            assert_eq!(again.loads_orders(), [(None, 3)], "after {wakes} wakes");
        }
        // The answer to the query itself is not waited for: its entry is written before.
        let (mut rig, tab) = Rig::with_paid_orders();
        rig.change(tab, |form| form.limit = String::from("3"));
        rig.mood(Mood::Refuses);
        rig.begins_to_run(tab, None);
        rig.closes();
        rig.mood(Mood::Answers);
        assert_eq!(rig.started_again().loads_orders(), [(None, 3)]);
    }

    #[test]
    fn come_back_with_a_query_that_asked_before_a_large_read() {
        covers!("UX-024", "PRD-015");
        for pauses in [0, 1, 2, 3, 5] {
            let (mut rig, tab) = Rig::with_paid_orders();
            rig.set("safety.large_read_items", 5);
            rig.change(tab, |form| form.limit = String::from("9"));
            rig.ask(Reading::Run(tab));
            rig.follow();
            for _ in 0..pauses {
                rig.clock.advance(SESSION_PAUSE);
                rig.follow();
            }
            // While it waits for the answer, the query before it is the one that ran.
            assert_eq!(rig.saved_tabs()[1].query, Some(1));
            if pauses == 5 {
                let mut asked = rig.started_again();
                asked.set("safety.large_read_items", 1_000);
                assert_eq!(asked.loads_orders(), [(Some(Returned::AsRun), 10)]);
            }
            let question = rig.front.firestore.question(Some(tab)).unwrap();
            rig.ask(Reading::Answer(question.asker, true));
            rig.closes();
            rig.set("safety.large_read_items", 1_000);
            let mut again = rig.started_again();
            assert_eq!(again.loads_orders(), [(None, 9)], "after {pauses} pauses");
        }
    }

    #[test]
    fn come_back_each_with_the_values_it_ran_with() {
        covers!("UX-024", "FS-057");
        // One tab, the same query with another value.
        let mut rig = Rig::with_orders();
        let tab = rig.open("orders");
        rig.collection(tab).builder.paste(&orders_asking("s"));
        rig.begins_to_run(tab, Some("paid"));
        rig.settle();
        assert_eq!(rig.ids(tab).len(), 10);
        rig.begins_to_run(tab, Some("lost"));
        rig.settle();
        assert_eq!(rig.ids(tab).len(), 0);
        assert_eq!(rig.started_again().loads_orders(), [(None, 0)]);

        // Two tabs with one text, closed at once.
        rig.act(Action::DuplicateTab(tab));
        let copy = rig.focused();
        rig.read(Reading::Load(copy));
        rig.begins_to_run(copy, Some("paid"));
        rig.begins_to_run(tab, Some("lost"));
        rig.closes();
        let loaded = rig.started_again().loads_orders();
        assert_eq!(loaded, [(None, 0), (None, 10)]);
    }

    #[test]
    fn come_back_with_a_long_query() {
        covers!("UX-024", "FS-055");
        let mut rig = Rig::with_orders();
        let tab = rig.open("orders");
        // Longer than the history lists with its entries.
        let long = orders_asking("s").replace(
            r#""EQUAL","value":{"$parameter":"s"}"#,
            &format!(
                r#""IN","value":{{"arrayValue":{{"values":[{{"stringValue":"paid"}},{{"stringValue":"{}"}}]}}}}"#,
                "n".repeat(5_000)
            ),
        );
        assert!(long.len() > 5_000);
        let builder = &mut rig.collection(tab).builder;
        builder.paste(&long);
        assert!(builder.refused().is_empty(), "{:?}", builder.refused());
        rig.begins_to_run(tab, None);
        rig.settle();
        assert_eq!(rig.ids(tab).len(), 10);
        assert_eq!(rig.started_again().loads_orders(), [(None, 10)]);
    }

    #[test]
    fn say_so_when_the_query_that_ran_is_not_kept() {
        covers!("UX-024");
        // Its entry could not be written.
        let mut rig = Rig::with_orders();
        let tab = rig.open("orders");
        rig.settle();
        rig.only(tab, "status", EQUAL, Draft::String(String::from("paid")));
        rig.refuses_saves(1);
        rig.begins_to_run(tab, None);
        rig.settle();
        assert_eq!(rig.ids(tab).len(), 10);
        rig.clear_history();
        rig.settle();
        let mut again = rig.started_again();
        assert_eq!(again.loads_orders(), [(Some(Returned::Gone), 20)]);

        // A run that does not come as far as its entry is waited for a while, and not longer.
        let (mut rig, tab) = Rig::with_paid_orders();
        rig.change(tab, |form| form.limit = String::from("3"));
        let stands_still = Rig::new();
        let stands_still = stands_still.engine.by(Caller::Interface);
        let own = std::mem::replace(&mut rig.front.engine, stands_still);
        rig.begins_to_run(tab, None);
        rig.front.engine = own;
        assert!(!rig.front.may_quit());
        rig.follow();
        assert!(!rig.front.quits(), "it was not waited for");
        rig.clock.advance(LAST_RUN_WAIT);
        rig.follow();
        assert!(rig.front.quits(), "it is waited for without end");
        let mut again = rig.started_again();
        assert_eq!(again.loads_orders(), [(Some(Returned::Gone), 20)]);
    }

    #[test]
    fn come_back_with_a_query_whose_first_read_was_refused() {
        covers!("UX-024");
        let refresh: fn(TabId) -> Reading = Reading::Refresh;
        for first in [Reading::Load, refresh] {
            for stops in [false, true] {
                let (mut rig, tab) = Rig::with_paid_orders();
                rig.read(Reading::Clear(tab));
                rig.mood(Mood::Refuses);
                rig.read(first(tab));
                if stops {
                    rig.ask(Reading::Refresh(tab));
                    rig.ask(Reading::Stop(tab));
                    rig.settle();
                } else {
                    rig.read(Reading::Refresh(tab));
                }
                rig.mood(Mood::Answers);
                assert_eq!(rig.started_again().loads_orders(), [(None, 10)]);
                rig.read(Reading::Clear(tab));
                rig.read(Reading::Load(tab));
                assert_eq!(rig.ids(tab).len(), 10, "it reads the whole collection");
            }
        }
    }

    #[test]
    fn are_asked_for_a_few_times_when_the_store_does_not_answer() {
        covers!("UX-024");
        let (first, _) = Rig::with_paid_orders();
        let begins = |refused: usize| {
            let mut rig = Rig::over(first.network.clone(), first.kv.clone(), first.keys.clone());
            rig.connection.clone_from(&first.connection);
            for _ in 0..50 {
                if matches!(rig.front.connections.load(), Some(Load::Ready(_))) {
                    break;
                }
                rig.wakes();
            }
            assert!(rig.front.workspace.is_empty(), "it was read before");
            for _ in 0..refused {
                let error = firecraft_model::Error::new(
                    firecraft_model::Category::Internal,
                    firecraft_model::error_code!("test.disk_busy"),
                );
                rig.kv.faults().fail_next(FakeKvStore::GET, error);
            }
            rig
        };
        let still = |rig: &mut Rig| (0..50).for_each(|_| rig.wakes());
        let left = |rig: &Rig| rig.kv.faults().pending();
        // One that passes is not even said.
        let mut rig = begins(1);
        still(&mut rig);
        assert!(rig.front.workspace.is_empty() && rig.front.session.problem().is_none());
        rig.clock.advance(SESSION_PAUSE);
        still(&mut rig);
        assert_eq!(rig.front.workspace.tabs().len(), 2);

        // It is asked for once each time, whatever wakes the window, and not for ever.
        let tries = usize::from(SESSION_TRIES);
        let mut rig = begins(tries + 1);
        for asked in 1..=tries {
            assert!(rig.front.session.problem().is_none());
            still(&mut rig);
            assert_eq!(left(&rig), tries + 1 - asked);
            rig.clock.advance(SESSION_PAUSE);
        }
        still(&mut rig);
        assert_eq!(left(&rig), 1);
        let said = rig.front.session.problem().expect("nothing is said");
        assert!(said.contains("test.disk_busy"), "{said}");
        // The user can ask for it, and then it begins anew.
        rig.act(Action::ReadTabsAgain);
        assert_eq!(left(&rig), 0);
        rig.clock.advance(SESSION_PAUSE);
        still(&mut rig);
        assert_eq!(rig.front.workspace.tabs().len(), 2);
        assert!(rig.front.session.problem().is_none());

        // A tab that is opened meanwhile stays, and is saved once the record can be read.
        let mut rig = begins(tries);
        for _ in 0..tries {
            still(&mut rig);
            rig.clock.advance(SESSION_PAUSE);
        }
        assert!(rig.front.session.problem().is_some());
        rig.act(Action::OpenConnection(rig.connection.clone()));
        rig.act(Action::NewTabAt(rig.root()));
        let open = rig.front.workspace.tabs().len();
        assert!(rig.front.session.problem().is_none());
        assert_eq!(rig.saved_tabs().len(), open);
    }

    #[test]
    fn with_large_views_are_read_once_and_not_with_every_wake() {
        covers!("UX-024");
        let rig = Rig::with_orders();
        let columns: Vec<_> = (0..900)
            .map(|at| format!(r#"{{"field":"a{at}","width":90}}"#))
            .collect();
        let mut large = tab(&rig.connection, "firestore.collection", "orders");
        large.view = Some(ViewState {
            view_kind: String::from("json"),
            columns: format!("[{}]", columns.join(",")),
            sort: String::from("[]"),
            filter: None,
            preview: String::new(),
        });
        rig.saves(
            Panes::Pane {
                tabs: vec![large; 20],
            },
            None,
        );
        let mut again = rig.started_again();
        let first = again.orders_tab();
        let view = |rig: &Rig, tab| rig.front.workspace.tab(tab).unwrap().visit().detail.clone();
        let before = view(&again, first);
        assert!(before.view.as_deref().unwrap().len() > 20_000);
        let read = VIEWS_READ.get();
        for _ in 0..50 {
            again.wakes();
        }
        assert_eq!(VIEWS_READ.get(), read, "nothing changed");
        assert_eq!(view(&again, first), before);
        // One that changes is read, and the others are not.
        again.read(Reading::Load(first));
        again.collection(first).looks.view = DataView::Tree;
        again.settle();
        let changed = VIEWS_READ.get() - read;
        assert!((1..=4).contains(&changed), "{changed} views were read");
        assert_ne!(view(&again, first), before);
    }

    #[test]
    fn are_saved_once_a_second_and_when_the_app_closes() {
        covers!("UX-024");
        let (mut rig, _) = Rig::with_paid_orders();
        rig.front.perform(
            Action::NewTabAt(rig.root()),
            super::super::LayoutClass::Expanded,
        );
        rig.follow();
        let count = |rig: &Rig| match rig.session().unwrap().panes {
            Panes::Pane { tabs } => tabs.len(),
            Panes::Split { .. } => 0,
        };
        assert_eq!(count(&rig), 2, "it was saved at once");
        assert_eq!(
            rig.front.session.due_in(rig.front.now()),
            Some(SESSION_PAUSE)
        );
        rig.clock.advance(SESSION_PAUSE);
        rig.follow();
        assert_eq!(count(&rig), 3);

        // Closing does not wait for the time, and does wait for the saving.
        rig.front.perform(
            Action::NewTabAt(rig.root()),
            super::super::LayoutClass::Expanded,
        );
        assert!(!rig.front.may_quit());
        assert!(!rig.front.quits());
        rig.follow();
        assert!(rig.front.quits());
        assert_eq!(count(&rig), 4);
        assert!(rig.front.may_quit());
    }

    /// The view changes them by itself: no action and no wake says so.
    #[test]
    fn are_saved_when_only_their_view_changed_once_the_pause_is_over() {
        covers!("UX-024");
        let (mut rig, tab) = Rig::with_paid_orders();
        let half = SESSION_PAUSE / 2;
        let due = |rig: &Rig| rig.front.session.due_in(rig.front.now());
        let kept = |rig: &Rig| rig.saved_tabs()[1].view.clone();
        rig.front.views_followed();
        let before = kept(&rig);
        for view in [DataView::Table, DataView::Json, DataView::Tree] {
            rig.collection(tab).looks.view = view;
            rig.front.note_views();
            assert_eq!(due(&rig), Some(SESSION_PAUSE), "it begins with the first");
        }
        rig.clock.advance(half);
        rig.collection(tab).looks.view = DataView::Panels;
        rig.front.note_views();
        assert_eq!(due(&rig), Some(half), "and does not begin anew");
        assert_eq!(kept(&rig), before);
        rig.clock.advance(half);
        rig.follow();
        let after = kept(&rig);
        assert_ne!(after, before);
        // One look for each time that something was changed, and none after a look.
        rig.front.views_followed();
        rig.front.note_views();
        assert_eq!(due(&rig), None);
        // What was handed out and not changed is not saved again.
        let _ = rig.collection(tab);
        rig.front.note_views();
        let written = rig.kv.committed();
        rig.clock.advance(SESSION_PAUSE);
        rig.follow();
        assert_eq!(rig.kv.committed(), written);
        assert_eq!(kept(&rig), after);
    }

    #[test]
    fn are_not_saved_for_their_view_once_nothing_is_kept() {
        covers!("UX-024", "SEC-092");
        // Everything is erased while the pause runs.
        let (mut rig, tab) = Rig::with_paid_orders();
        rig.front.data.ask_erase(&rig.front.engine);
        rig.follow();
        rig.collection(tab).looks.view = DataView::Tree;
        rig.front.note_views();
        assert!(rig.front.session.due_in(rig.front.now()).is_some());
        let engine = rig.front.engine.clone();
        rig.front.data.confirm_erase(&engine, "erase");
        rig.also_sends("data.erase_all");
        rig.clock.advance(SESSION_PAUSE);
        rig.settle();
        assert!(rig.session().is_none(), "it was saved after that");

        // The saved tabs are removed: that begins no pause.
        let (mut rig, tab) = Rig::with_paid_orders();
        let family = DataFamily::WorkspaceSession;
        rig.front.data.ask_clear(&rig.front.engine, family);
        rig.follow();
        let engine = rig.front.engine.clone();
        rig.front.data.confirm_clear(&engine);
        rig.collection(tab).looks.view = DataView::Tree;
        rig.front.note_views();
        assert!(rig.front.session.due_in(rig.front.now()).is_none());
        rig.also_sends("data.clear");
        rig.settle();
        assert!(rig.session().is_none());

        // Another instance has the store by now, or its key went.
        let (mut rig, tab) = Rig::with_paid_orders();
        for state in [StoreState::Closed, StoreState::HeldElsewhere] {
            rig.front.state = state;
            rig.collection(tab).looks.view = DataView::Tree;
            rig.front.note_views();
            assert!(rig.front.session.due_in(rig.front.now()).is_none());
        }
    }

    #[test]
    fn are_not_what_the_app_closes_over_when_something_was_typed_meanwhile() {
        covers!("UX-365", "UX-024");
        let (mut rig, tab, spot) = Rig::with_alice();
        let edit = rig.edit(tab, &spot);
        let typed = || Draft::String(String::from("Alicia"));
        // It is typed while the tabs are being saved: that is asked about, and nothing closes.
        rig.closes_with_a_new_tab();
        rig.types(edit, "name", typed());
        rig.wakes();
        assert!(!rig.front.quits(), "the edit is lost");
        let leaving = rig.front.leaving().expect("nothing is asked");
        let number = leaving.number;
        assert!(leaving.quits());
        rig.front.answer_leaving(number, Leave::Stay);
        rig.settle();
        assert!(!rig.front.quits());

        // Another question that is open then is not answered by the end of the saving.
        rig.types(edit, "name", Draft::String(String::from("Alice")));
        rig.closes_with_a_new_tab();
        rig.types(edit, "name", typed());
        let close = Action::CloseTab(tab);
        rig.front.perform(close, LayoutClass::Expanded);
        let number = rig.front.leaving().unwrap().number;
        rig.wakes();
        assert!(!rig.front.quits());
        assert_eq!(rig.front.leaving().unwrap().number, number);
        rig.front.answer_leaving(number, Leave::Discard);
        rig.settle();
        assert!(!rig.front.quits(), "only the tab was to close");
        assert!(rig.front.workspace.tab(tab).is_none());

        // After an answer about closing, too, it looks once more.
        let (mut rig, tab, spot) = Rig::with_alice();
        let edit = rig.edit(tab, &spot);
        rig.types(edit, "name", typed());
        rig.front
            .perform(Action::NewTabAt(rig.root()), LayoutClass::Expanded);
        assert!(!rig.front.may_quit());
        let bob = rig.root().at("users/bob");
        let number = rig.front.leaving().unwrap().number;
        rig.front.answer_leaving(number, Leave::Discard);
        assert!(!rig.front.quits(), "the tabs are being saved");
        rig.read(Reading::OpenInNewTab(bob.clone()));
        assert!(rig.front.quits(), "nothing was unsaved");
    }

    #[test]
    fn are_saved_and_the_app_closes_with_the_next_wake() {
        covers!("UX-024");
        let (mut rig, _) = Rig::with_paid_orders();
        rig.closes_with_a_new_tab();
        rig.wakes();
        assert!(rig.front.quits());
        assert_eq!(rig.saved_tabs().len(), 3);
        // Asked a second time, it does not wait.
        let (mut rig, _) = Rig::with_paid_orders();
        rig.closes_with_a_new_tab();
        assert!(rig.front.may_quit());
    }

    #[test]
    fn are_sent_again_a_few_times_when_they_could_not_be_saved() {
        covers!("UX-024");
        let (mut rig, _) = Rig::with_paid_orders();
        rig.refuses_saves(SESSION_TRIES - 1);
        rig.act(Action::NewTabAt(rig.root()));
        assert_eq!(rig.saved_tabs().len(), 3, "it was not tried again");
        // Closing sends them again at once, and does not try for ever.
        rig.refuses_saves(1);
        rig.closes_with_a_new_tab();
        rig.follow();
        assert!(rig.front.quits());
        assert_eq!(rig.saved_tabs().len(), 4);
        let (mut rig, _) = Rig::with_paid_orders();
        rig.refuses_saves(SESSION_TRIES + 20);
        rig.closes_with_a_new_tab();
        rig.follow();
        assert!(rig.front.quits());
        assert_eq!(rig.saved_tabs().len(), 2);
    }

    #[test]
    fn beyond_the_bounds_of_a_record_are_not_restored_and_not_saved_over() {
        covers!("UX-024");
        let deep = |segments: usize| vec!["a"; segments].join("/");
        let (rig, _) = Rig::with_paid_orders();
        let id = rig.connection.clone();
        let many = |count| vec![tab(&id, "firestore.database", ""); count];
        let one = |path: &str| vec![tab(&id, "firestore.document", path)];
        for (tabs, reads) in [
            (many(RESTORED_TABS), true),
            (many(RESTORED_TABS + 1), false),
            (one(&deep(RESTORED_SEGMENTS)), true),
            (one(&deep(RESTORED_SEGMENTS + 2)), false),
            (one(&format!("a/{}", "b".repeat(RESTORED_TEXT - 2))), true),
            (one(&format!("a/{}", "b".repeat(RESTORED_TEXT - 1))), false),
        ] {
            let count = tabs.len();
            rig.saves(Panes::Pane { tabs }, None);
            let before = rig.session();
            let mut again = rig.started_again();
            assert_eq!(again.front.session.problem().is_none(), reads, "{count}");
            assert_eq!(
                again.front.workspace.tabs().len(),
                if reads { count } else { 0 }
            );
            if !reads {
                again.act(Action::OpenConnection(id.clone()));
                assert_eq!(again.session(), before, "it was saved over");
            }
        }
        // What the user opens beyond them is not saved, so that the record can be read again.
        let tabs = many(RESTORED_TABS);
        rig.saves(Panes::Pane { tabs }, None);
        let mut again = rig.started_again();
        again.act(Action::NewTabAt(again.root()));
        assert_eq!(again.front.workspace.tabs().len(), RESTORED_TABS + 1);
        assert_eq!(again.saved_tabs().len(), RESTORED_TABS);
    }

    #[test]
    fn keep_what_this_version_does_not_know_of_their_view() {
        covers!("UX-024");
        let (rig, _) = Rig::with_paid_orders();
        let mut later = tab(&rig.connection, "firestore.collection", "orders");
        later.page_size = Some(20);
        later.saved_view = Some(String::from("Mine"));
        later.view = Some(ViewState {
            view_kind: String::from("json"),
            columns: String::from("[{\"field\":\"total\"}]"),
            sort: String::from("[\"total\"]"),
            filter: Some(String::from("{\"field\":\"status\"}")),
            preview: String::from("{\"mode\":\"short\",\"cards\":\"table\",\"query\":\"as_run\"}"),
        });
        let mut board = later.clone();
        board.view.as_mut().unwrap().view_kind = String::from("board");
        let tabs = vec![later.clone(), board.clone()];
        rig.saves(Panes::Pane { tabs }, None);
        let mut again = rig.started_again();
        again.act(Action::NewTabAt(again.root()));
        let of_orders = |rig: &Rig| {
            let tabs = rig.saved_tabs().into_iter();
            tabs.filter(|tab| tab.path == "orders").collect::<Vec<_>>()
        };
        assert_eq!(of_orders(&again), [later.clone(), board.clone()]);
        // Once the user changes the view, that is all that changes.
        let first = again.front.workspace.tabs()[0].id();
        again.act(Action::ShowTab(first));
        again.read(Reading::Load(first));
        again.collection(first).looks.view = DataView::Tree;
        again.act(Action::PinTab(first));
        later.view.as_mut().unwrap().view_kind = String::from("tree");
        later.pinned = true;
        assert_eq!(of_orders(&again), [later, board]);
    }

    #[test]
    fn of_a_connection_that_cannot_be_read_stay_in_place_and_are_saved_unchanged() {
        covers!("UX-024");
        let (mut rig, first) = Rig::with_paid_orders();
        let records = Table::new("records");
        let known: Vec<_> = rig.kv.entries(records).into_iter().map(|it| it.0).collect();
        let other = rig.add_emulator("demo-other", "There");
        rig.settle();
        rig.act(Action::DuplicateTab(first));
        let there = rig.front.workspace.focused_tab().unwrap().id();
        rig.act(Action::SetConnection(there, other.clone()));
        rig.read(Reading::Load(there));
        rig.act(Action::OpenConnection(rig.connection.clone()));
        let before = rig.saved_tabs();
        assert_eq!(before[2].connection, other);
        assert!(before[2].query.is_some() && before[2].view.is_some());

        let mut kept = None;
        for (key, value) in rig.kv.entries(records) {
            if key.starts_with(b"connections/") && !known.contains(&key) {
                let mut damaged = value.clone();
                *damaged.last_mut().unwrap() ^= 1;
                rig.kv.tamper(records, key.clone(), damaged);
                kept = Some((key, value));
            }
        }
        let (key, value) = kept.expect("the connection is not found");
        let mut again = rig.started_again();
        let workspace = &again.front.workspace;
        let of: Vec<_> = workspace
            .tabs()
            .iter()
            .map(|tab| tab.visit().place.connection.clone())
            .collect();
        assert_eq!(of[2], other, "it is gone, or in another place");
        assert!(again.front.session.withholds(&other));
        let there = workspace.tabs()[2].id();
        // Nothing can be read with it, and it is saved again as it was.
        again.act(Action::ShowTab(there));
        again.read(Reading::Load(there));
        assert_eq!(again.asked(), Vec::<String>::new());
        let first = again.front.workspace.tabs()[0].id();
        again.act(Action::PinTab(first));
        let after = again.saved_tabs();
        assert!(after[0].pinned);
        assert_eq!(after[1..], before[1..]);
        // Once its connection can be read again, it is as it was left.
        rig.kv.tamper(records, key, value);
        let mut later = rig.started_again();
        assert!(!later.front.session.withholds(&other));
        let back = later.front.workspace.tabs()[2].id();
        later.act(Action::ShowTab(back));
        let spot = Spot::database(&other, "(default)").at("orders");
        let runs = later.front.firestore.runs_again(back, &spot);
        assert_eq!(runs.as_deref(), Some("1 condition"));
        // With another connection it works, without the query that only the old one had.
        let here = again.connection.clone();
        again.act(Action::SetConnection(there, here));
        let spot = again.root().at("orders");
        assert_eq!(
            again.front.firestore.returned(there, &spot),
            Some(Returned::Gone)
        );
    }

    #[test]
    fn hand_a_query_on_that_is_still_being_read() {
        covers!("UX-021", "UX-022", "UX-309");
        let (mut rig, _) = Rig::with_paid_orders();
        let there = rig.add_emulator("demo-other", "There");
        rig.settle();
        let does = |again: &mut Rig, action| again.front.perform(action, LayoutClass::Expanded);
        for direction in [None, Some(Direction::Right)] {
            let mut again = rig.begins_again();
            let area = rig.front.workspace_area();
            again.front.set_workspace_area(area);
            let orders = again.orders_tab();
            let copied = match direction {
                None => Action::DuplicateTab(orders),
                Some(direction) => Action::Split(orders, direction),
            };
            does(&mut again, copied);
            let copy = again.focused();
            assert_ne!(copy, orders);
            again.settle();
            again.loads_paid_orders(copy);
            again.loads_paid_orders(orders);
        }
        let mut again = rig.begins_again();
        let orders = again.orders_tab();
        does(&mut again, Action::CloseTab(orders));
        again.wakes();
        does(&mut again, Action::ReopenTab(0));
        let back = again.focused();
        again.settle();
        again.loads_paid_orders(back);

        let mut again = rig.begins_again();
        let orders = again.orders_tab();
        does(&mut again, Action::SetConnection(orders, there.clone()));
        again.settle();
        let spot = Spot::database(&there, "(default)").at("orders");
        let runs = again.front.firestore.runs_again(orders, &spot);
        assert_eq!(runs.as_deref(), Some("1 condition"));
        assert_eq!(again.asked(), Vec::<String>::new());
    }

    /// The query of the pattern whose user is asked for, with the status that is paid.
    fn paid_of_any_user() -> String {
        serde_json::json!({
            "firecraft": "query", "formatVersion": 1, "parent": "users/{uid}", "parameters": [],
            "structuredQuery": {
                "from": [{"collectionId": "orders"}],
                "where": {"fieldFilter": {"field": {"fieldPath": "status"}, "op": "EQUAL",
                                          "value": {"stringValue": "paid"}}},
            },
        })
        .to_string()
    }

    #[test]
    fn come_back_with_a_query_that_asked_for_an_id_in_its_path() {
        covers!("UX-024", "FS-057");
        let mut rig = Rig::new();
        for (path, status) in [
            ("users/alice/orders/a1", "paid"),
            ("users/alice/orders/a2", "open"),
            ("users/alice/orders/a3", "open"),
            ("users/bob/orders/b1", "paid"),
        ] {
            rig.put(path, serde_json::json!({"status": {"stringValue": status}}));
        }
        let tab = rig.open("users/alice/orders");
        rig.collection(tab).paste_query(&paid_of_any_user());
        rig.ask(Reading::Run(tab));
        rig.read(Reading::Settle(true));
        assert_eq!(rig.ids(tab), ["a1"]);
        assert_eq!(rig.saved_tabs()[1].query, Some(1));

        let mut again = rig.started_again();
        let tab = again.focused();
        let spot = again.root().at("users/alice/orders");
        assert_eq!(again.front.firestore.returned(tab, &spot), None);
        again.act(Action::PinTab(tab));
        let mut saved = again.saved_tabs().into_iter();
        let saved = saved.find(|tab| tab.path == "users/alice/orders");
        assert_eq!(saved.unwrap().query, Some(1));
        again.read(Reading::Load(tab));
        assert_eq!(again.ids(tab), ["a1"]);

        // Its entry says whose orders they were: in the tab of another user it is not taken.
        let mut tabs = rig.saved_tabs();
        tabs.retain(|tab| tab.query.is_some());
        tabs[0].path = String::from("users/bob/orders");
        rig.saves(Panes::Pane { tabs }, None);
        let again = rig.started_again();
        let bob = again.front.workspace.tabs()[0].id();
        let spot = again.root().at("users/bob/orders");
        let returned = again.front.firestore.returned(bob, &spot);
        assert_eq!(returned, Some(Returned::Gone));
    }

    #[test]
    fn keep_their_query_when_the_history_does_not_answer() {
        covers!("UX-024");
        let (rig, _) = Rig::with_paid_orders();
        let busy = |rig: &Rig| {
            let error = firecraft_model::Error::new(
                firecraft_model::Category::Internal,
                firecraft_model::error_code!("test.disk_busy"),
            );
            rig.kv.faults().fail_next(FakeKvStore::GET, error);
        };
        let of_orders = |rig: &Rig| {
            let tabs = rig.saved_tabs().into_iter();
            let mut tabs = tabs.filter(|tab| tab.path == "orders");
            tabs.next().unwrap().query
        };
        // One that passes is not even said.
        let mut again = rig.begins_again();
        busy(&again);
        again.follow();
        assert_eq!(again.kv.faults().pending(), 0);
        assert_eq!(again.returned(), Some(Returned::Reading));
        again.clock.advance(SESSION_PAUSE);
        again.follow();
        assert_eq!(again.returned(), None);
        let orders = again.orders_tab();
        again.loads_paid_orders(orders);

        // It is not asked for without end, and what is saved goes on naming the query.
        let fails = |rig: &Rig| {
            let mut again = rig.begins_again();
            for _ in 0..SESSION_TRIES {
                assert_eq!(again.returned(), Some(Returned::Reading));
                busy(&again);
                again.follow();
                assert_eq!(again.kv.faults().pending(), 0);
                again.clock.advance(SESSION_PAUSE);
            }
            busy(&again);
            again.follow();
            assert_eq!(again.kv.faults().pending(), 1, "it was asked for again");
            // Something else meets that one.
            let engine = again.engine.by(Caller::Interface);
            let mut other = engine.call::<Get>(GetParams {});
            again.spawner.run_until_stalled();
            assert!(block_on(other.outcome()).unwrap().is_err());
            assert_eq!(again.returned(), Some(Returned::Unread("test.disk_busy")));
            again
        };
        let mut again = fails(&rig);
        let orders = again.orders_tab();
        assert!(again.returned().unwrap().said().contains("test.disk_busy"));
        again.act(Action::PinTab(orders));
        assert_eq!(of_orders(&again), Some(1));
        assert_eq!(again.started_again().loads_orders(), [(None, 10)]);
        again.forget();
        // Opening its collection leads to the tab, which says what there is to choose from.
        assert_eq!(again.open("orders"), orders);
        assert_eq!(again.asked(), Vec::<String>::new());
        again.read(Reading::ReadQueryAgain(orders));
        assert_eq!(again.returned(), None);
        again.loads_paid_orders(orders);

        // The user can load the tab without it, as it was looked at.
        let mut again = fails(&rig);
        let orders = again.orders_tab();
        again.read(Reading::Load(orders));
        assert_eq!(again.ids(orders).len(), 20);
        assert_eq!(again.collection(orders).looks.view, DataView::Json);
        assert_eq!(again.returned(), None);
        assert_eq!(of_orders(&again), None);
    }

    #[test]
    fn come_back_with_the_query_before_one_that_was_not_answered() {
        covers!("UX-024", "PRD-015");
        // The tab was restored, and nothing was read in it.
        let (rig, _) = Rig::with_paid_orders();
        let mut again = rig.started_again();
        let tab = again.orders_tab();
        again.mood(Mood::Refuses);
        again.read(Reading::Load(tab));
        again.mood(Mood::Answers);
        again.set("safety.large_read_items", 5);
        again.change(tab, |form| form.limit = String::from("9"));
        again.read(Reading::Run(tab));
        assert!(again.front.firestore.question(Some(tab)).is_some());
        let mut third = again.started_again();
        third.set("safety.large_read_items", 1_000);
        assert_eq!(third.loads_orders(), [(Some(Returned::AsRun), 10)]);

        // What was read is let go while the question is open.
        let (mut rig, tab) = Rig::with_paid_orders();
        rig.set("safety.large_read_items", 5);
        rig.change(tab, |form| form.limit = String::from("9"));
        rig.read(Reading::Run(tab));
        assert!(rig.front.firestore.question(Some(tab)).is_some());
        rig.read(Reading::Clear(tab));
        let mut again = rig.started_again();
        again.set("safety.large_read_items", 1_000);
        assert_eq!(again.loads_orders(), [(Some(Returned::AsRun), 10)]);
    }

    #[test]
    fn come_back_with_a_query_whose_collection_was_opened_again() {
        covers!("UX-024");
        let (mut rig, tab) = Rig::with_paid_orders();
        let _ = rig.open("orders/o00");
        assert_eq!(rig.open("orders"), tab);
        assert_eq!(rig.ids(tab).len(), 20);
        assert_eq!(rig.started_again().loads_orders(), [(None, 10)]);
        // It was not loaded since the start before.
        let mut again = rig.started_again();
        let tab = again.open("orders");
        assert_eq!(again.ids(tab).len(), 20);
        assert_eq!(again.started_again().loads_orders(), [(None, 10)]);
        // One that was changed since is as it was run.
        again.change(tab, |form| form.limit = String::from("3"));
        again.settle();
        let loaded = again.started_again().loads_orders();
        assert_eq!(loaded, [(Some(Returned::AsRun), 10)]);
        // One that was taken away is not wanted back.
        again.collection(tab).clear_query();
        again.settle();
        assert_eq!(again.started_again().loads_orders(), [(None, 20)]);
    }

    #[test]
    fn come_back_with_what_was_calculated_or_say_that_it_was_not() {
        covers!("UX-024", "FS-055", "FS-047");
        let written = |rig: &mut Rig| {
            let tab = rig.orders_tab();
            rig.collection(tab).builder.form().aggregations.len()
        };
        // The documents were read, and nothing was calculated.
        let (mut rig, tab) = Rig::with_paid_orders();
        let _ = rig.change(tab, Form::add_aggregation);
        rig.read(Reading::Run(tab));
        let mut again = rig.started_again();
        assert_eq!(again.loads_orders(), [(Some(Returned::WithoutTotals), 10)]);
        assert_eq!(written(&mut again), 0);

        // Once it is calculated too, that is the run with both.
        rig.read(Reading::Calculate(tab));
        let mut again = rig.started_again();
        assert_eq!(again.loads_orders(), [(None, 10)]);
        assert_eq!(written(&mut again), 1);
        // Loading reads the documents alone.
        let tab = again.orders_tab();
        assert!(again.collection(tab).totals().asked().is_none());
        assert_eq!(again.started_again().loads_orders(), [(None, 10)]);

        // Nothing but the calculation was asked for.
        let mut rig = Rig::with_orders();
        let tab = rig.open("orders");
        rig.only(tab, "status", EQUAL, Draft::String(String::from("paid")));
        let _ = rig.change(tab, Form::add_aggregation);
        rig.read(Reading::Calculate(tab));
        let mut again = rig.started_again();
        assert_eq!(again.loads_orders(), [(None, 10)]);
        assert_eq!(written(&mut again), 1);

        // Of the whole collection, which has no query of its own.
        let mut rig = Rig::with_orders();
        let tab = rig.open("orders");
        let _ = rig.change(tab, Form::add_aggregation);
        rig.settle();
        let said = Some(Returned::WithoutTotals);
        assert_eq!(rig.started_again().loads_orders(), [(said, 20)]);
        rig.read(Reading::Calculate(tab));
        let mut again = rig.started_again();
        assert_eq!(again.loads_orders(), [(None, 20)]);
        assert_eq!(written(&mut again), 1);
    }

    #[test]
    fn come_back_with_the_query_whose_rows_are_shown_whatever_was_calculated_since() {
        covers!("UX-024", "FS-055");
        let (mut rig, tab) = Rig::with_paid_orders();
        let count = rig.change(tab, |form| {
            form.limit = String::from("3");
            form.add_aggregation()
        });
        rig.read(Reading::Calculate(tab));
        assert_eq!(rig.saved_tabs()[1].query, Some(2));
        rig.change(tab, |form| {
            form.limit.clear();
            form.remove_field(count);
        });
        rig.settle();
        assert_eq!(rig.ids(tab).len(), 10);
        assert_eq!(rig.saved_tabs()[1].query, Some(1));
        assert_eq!(rig.started_again().loads_orders(), [(None, 10)]);
    }

    #[test]
    fn whose_query_was_not_read_before_they_were_moved_say_that() {
        covers!("UX-024", "UX-309");
        for database in [false, true] {
            for refused in [false, true] {
                let (mut rig, _) = Rig::with_paid_orders();
                let here = rig.connection.clone();
                let there = rig.add_emulator("demo-other", "There");
                rig.settle();
                let mut again = rig.begins_again();
                let tab = again.orders_tab();
                let fails = |rig: &mut Rig| {
                    let error = firecraft_model::Error::new(
                        firecraft_model::Category::Internal,
                        firecraft_model::error_code!("test.disk_busy"),
                    );
                    rig.kv.faults().fail_next(FakeKvStore::GET, error);
                    rig.follow();
                    rig.clock.advance(SESSION_PAUSE);
                };
                let tries = if refused { SESSION_TRIES } else { 1 };
                (0..tries).for_each(|_| fails(&mut again));
                let move_to = |rig: &mut Rig, back: bool| {
                    let action = match (database, back) {
                        (true, true) => Action::SetDatabase(tab, String::from("(default)")),
                        (true, false) => Action::SetDatabase(tab, String::from("other")),
                        (false, true) => Action::SetConnection(tab, here.clone()),
                        (false, false) => Action::SetConnection(tab, there.clone()),
                    };
                    rig.front.perform(action, LayoutClass::Expanded);
                };
                let saved = |rig: &Rig| {
                    let tabs = rig.saved_tabs().into_iter();
                    let mut tabs = tabs.filter(|tab| tab.path == "orders");
                    tabs.next().unwrap().query
                };
                move_to(&mut again, false);
                if refused {
                    again.settle();
                    assert_eq!(saved(&again), None, "an entry of another place is named");
                    // Gone back to where it ran, the tab names its entry again.
                    move_to(&mut again, true);
                    again.settle();
                    assert_eq!(saved(&again), Some(1));
                    move_to(&mut again, false);
                    again.settle();
                    // Until it is loaded, it is said at every start.
                    let mut third = again.started_again();
                    for _ in 0..2 {
                        let spot = third.front.spot_of(third.orders_tab()).unwrap();
                        let said = third.front.firestore.returned(third.orders_tab(), &spot);
                        assert_eq!(said, Some(Returned::LeftBehind));
                        let tab = third.orders_tab();
                        third.act(Action::PinTab(tab));
                        third = third.started_again();
                    }
                } else {
                    // It still comes when the history gives it after all.
                    again.settle();
                    again.clock.advance(SESSION_PAUSE);
                    again.settle();
                    let spot = again.front.spot_of(tab).unwrap();
                    assert_eq!(again.front.firestore.returned(tab, &spot), None);
                    let runs = again.front.firestore.runs_again(tab, &spot);
                    assert_eq!(runs.as_deref(), Some("1 condition"));
                }
            }
        }
    }

    #[test]
    fn say_what_became_of_their_query_until_they_are_loaded() {
        covers!("UX-024");
        let mut never_run = Rig::with_orders();
        let tab = never_run.open("orders");
        never_run.only(tab, "status", EQUAL, Draft::String(String::from("paid")));
        never_run.settle();
        let (mut edited, tab) = Rig::with_paid_orders();
        edited.change(tab, |form| form.limit = String::from("3"));
        edited.settle();
        let (mut cleared, _) = Rig::with_paid_orders();
        cleared.clear_history();
        let (mut calculates, tab) = Rig::with_paid_orders();
        let _ = calculates.change(tab, Form::add_aggregation);
        calculates.settle();
        for (rig, said) in [
            (never_run, Returned::NeverRun),
            (edited, Returned::AsRun),
            (cleared, Returned::Gone),
            (calculates, Returned::WithoutTotals),
        ] {
            let mut again = rig.started_again();
            for _ in 0..3 {
                assert_eq!(again.returned(), Some(said));
                // The tabs are saved again, and the tab was not loaded.
                let tab = again.orders_tab();
                again.act(Action::PinTab(tab));
                again = again.started_again();
            }
            let _ = again.loads_orders();
            assert_eq!(again.started_again().returned(), None, "{said:?}");
        }
    }

    #[test]
    fn beyond_the_bounds_are_not_saved_over_when_a_tab_was_opened_first() {
        covers!("UX-024");
        let (first, _) = Rig::with_paid_orders();
        let id = first.connection.clone();
        let tabs = vec![tab(&id, "firestore.database", ""); RESTORED_TABS + 1];
        first.saves(Panes::Pane { tabs }, None);
        let before = first.session();
        let mut rig = Rig::over(first.network.clone(), first.kv.clone(), first.keys.clone());
        rig.connection.clone_from(&id);
        for _ in 0..50 {
            if matches!(rig.front.connections.load(), Some(Load::Ready(_))) {
                break;
            }
            rig.wakes();
        }
        assert!(rig.front.workspace.is_empty(), "it was read before");
        let does = |rig: &mut Rig, action| rig.front.perform(action, LayoutClass::Expanded);
        does(&mut rig, Action::OpenConnection(id));
        let new = Action::NewTabAt(rig.root());
        does(&mut rig, new);
        let open = rig.front.workspace.tabs().len();
        rig.settle();
        assert!(rig.front.session.problem().is_some(), "nothing is said");
        assert_eq!(rig.front.workspace.tabs().len(), open);
        assert_eq!(rig.session(), before);
    }

    #[test]
    fn stay_cleared_whatever_was_to_be_saved_just_then() {
        covers!("UX-024", "LOC-042");
        let family = DataFamily::WorkspaceSession;
        // A tab was changed and is not saved yet, and it is asked whether to clear what is.
        let asks = || {
            let (mut rig, tab) = Rig::with_paid_orders();
            rig.front
                .perform(Action::PinTab(tab), LayoutClass::Expanded);
            rig.front.data.ask_clear(&rig.front.engine, family);
            rig.follow();
            rig
        };
        let confirms = |rig: &mut Rig| {
            let engine = rig.front.engine.clone();
            rig.front.data.confirm_clear(&engine);
            assert!(rig.front.data.clear.is_none(), "it was not confirmed");
            assert!(rig.front.data.is_clearing(family));
        };
        for under_way in [false, true] {
            let mut rig = asks();
            rig.clock.advance(SESSION_PAUSE);
            rig.spawner.run_until_stalled();
            if under_way {
                // The pause is over and the save is sent. The clearing is sent after it ended.
                rig.front.follow();
                confirms(&mut rig);
                assert!(rig.front.data.holds_a_removal(), "both are under way");
            } else {
                // The clearing is sent first, and the same wake finds the pause over.
                confirms(&mut rig);
                assert!(!rig.front.data.holds_a_removal());
                rig.front.follow();
            }
            rig.also_sends("data.clear");
            rig.settle();
            assert!(!rig.front.data.is_clearing(family));
            assert!(rig.session().is_none(), "it was saved again: {under_way}");
            // The next change of the tabs is saved.
            rig.act(Action::NewTabAt(rig.root()));
            assert_eq!(rig.saved_tabs().len(), 3);
        }
        // Closing waits for it too, and writes nothing after it.
        let mut rig = asks();
        confirms(&mut rig);
        assert!(!rig.front.may_quit());
        rig.closes();
        assert!(rig.session().is_none());
    }

    #[test]
    fn of_a_damaged_record_are_inert() {
        covers!("UX-024");
        let rig = Rig::with_orders();
        let id = &rig.connection;
        let mut odd = tab(id, "firestore.collection", "orders/\u{202e}//..");
        odd.title = Some("x".repeat(5_000));
        odd.query = Some(u64::MAX);
        let tabs = vec![
            tab(id, "firestore.document", "orders"),
            tab(id, "later.type", "somewhere"),
            odd,
        ];
        rig.saves(
            Panes::Pane { tabs },
            Some(Focused {
                pane: 9,
                tab: u32::MAX,
            }),
        );
        let mut again = rig.started_again();
        let tabs: Vec<TabId> = again
            .front
            .workspace
            .tabs()
            .iter()
            .map(|it| it.id())
            .collect();
        assert_eq!(tabs.len(), 3);
        assert_eq!(again.asked(), Vec::<String>::new());
        for tab in &tabs {
            let title = again.front.tab_title(*tab);
            assert!(title.chars().count() <= TITLE_CHARACTERS && !title.contains('\u{202e}'));
            again.read(Reading::Load(*tab));
            again.read(Reading::Refresh(*tab));
        }
        assert!(format!("{:?}", again.front).len() < 1_000);
    }

    fn field(name: &str) -> ColumnKey {
        ColumnKey::Field(FieldPath::of(name).unwrap())
    }

    /// The IDs of `tab` in the order that its rows are shown in.
    fn in_order(rig: &Rig, tab: TabId) -> Vec<String> {
        let collection = rig.front.firestore.collection(tab).unwrap();
        let order = collection.order();
        let rows = (0..order.len()).filter_map(|place| order.row_at(place));
        rows.map(|row| collection.rows().get(row).unwrap().id.clone())
            .collect()
    }

    #[test]
    fn have_their_columns_sorting_and_page_size_again() {
        covers!("UX-024", "FS-009");
        let mut rig = Rig::with_orders();
        let tab = rig.open("orders");
        rig.act(Action::AskPageSize(tab));
        rig.front.set_page_size("12").unwrap();
        rig.read(Reading::Refresh(tab));
        assert_eq!(rig.ids(tab).len(), 12);
        rig.arrange(tab, Arrange::Width(field("total"), Some(123.0)));
        rig.arrange(tab, Arrange::Hide(field("to"), true));
        rig.arrange(tab, Arrange::Step(field("total"), true));
        rig.collection(tab).sort_loaded(Some(("total", true)));
        rig.settle();
        let saved = rig.saved_tabs().pop().unwrap();
        assert_eq!(saved.page_size, Some(12));
        let view = saved.view.unwrap();
        assert_eq!(view.sort, r#"[{"field":"total","descending":true}]"#);
        for part in [r#""total","width":123"#, r#""to","hidden":true"#] {
            assert!(view.columns.contains(part), "{}", view.columns);
        }

        let mut again = rig.started_again();
        let tab = again.orders_tab();
        assert_eq!(again.asked(), Vec::<String>::new());
        assert_eq!(again.front.page_size(tab), 12);
        assert_eq!(again.session(), rig.session(), "it is saved as it was");
        again.read(Reading::Load(tab));
        let ids = in_order(&again, tab);
        assert_eq!((ids.len(), ids[0].as_str()), (12, "o11"));
        assert_eq!(again.drawn(tab), "/ total status");
        let collection = again.front.firestore.collection(tab).unwrap();
        assert_eq!(collection.laid().width_of(&field("total")), Some(123.0));
        assert_eq!(again.session(), rig.session());

        // The setting is followed again once the tab has no size of its own.
        again.act(Action::AskPageSize(tab));
        again.front.set_page_size(" ").unwrap();
        again.read(Reading::Refresh(tab));
        assert_eq!(again.ids(tab).len(), 20);
        assert!(again.saved_tabs().iter().all(|tab| tab.page_size.is_none()));
    }

    #[test]
    fn have_the_columns_again_that_were_added_and_split() {
        covers!("UX-024");
        let mut rig = Rig::with_orders();
        let one = serde_json::json!({"integerValue": "1"});
        let map = serde_json::json!({"mapValue": {"fields": {"in": one}}});
        rig.put("orders/o00", serde_json::json!({"m": map}));
        let tab = rig.open("orders");
        let at = |path: &str| {
            let path = firecraft_model::firestore::FieldPath::parse(path);
            crate::data_views::layout::ColumnKey::Field(path.unwrap())
        };
        rig.arrange(tab, Arrange::Split(at("m"), true));
        rig.arrange(tab, Arrange::Add(at("a.b")));
        rig.arrange(tab, Arrange::Width(at("a.b"), Some(77.0)));
        rig.collection(tab).sort_loaded(Some(("m.in", false)));
        rig.settle();
        let drawn = rig.drawn(tab);
        assert!(drawn.contains("m.in") && drawn.ends_with("a.b"), "{drawn}");

        let mut again = rig.started_again();
        let tab = again.orders_tab();
        again.read(Reading::Load(tab));
        assert_eq!(again.drawn(tab), drawn);
        assert_eq!(
            again.collection(tab).laid().width_of(&at("a.b")),
            Some(77.0)
        );
        assert!(!again.collection(tab).sort().is_empty());
        assert_eq!(again.session(), rig.session());
    }

    #[test]
    fn keep_the_values_of_documents_and_filters_to_themselves() {
        covers!("UX-024", "SEC-091");
        let mut rig = Rig::with_orders();
        rig.put(
            "orders/secret-id",
            serde_json::json!({"status": {"stringValue": "secret-value"}}),
        );
        let tab = rig.open("orders");
        let (settings, _) = rig.front.display();
        let time = std::sync::Arc::new(firecraft_ports::fakes::FakeTimeFormat::default());
        let display = (settings, crate::dates::SystemTime::new(time));
        let edition = firecraft_model::firestore::Edition::Standard;
        let set = |filter: &mut LocalFilter| filter.set_text("secret-value");
        rig.collection(tab).change_filter(set, display, edition);
        assert_eq!(rig.collection(tab).passes().unwrap().len(), 1);
        rig.collection(tab).sort_loaded(Some(("status", false)));
        rig.arrange(tab, Arrange::Width(field("status"), Some(90.0)));
        rig.settle();
        let saved = serde_json::to_string(&rig.session()).unwrap();
        assert!(
            saved.contains("status") && !saved.contains("secret"),
            "{saved}"
        );
        assert!(!format!("{:?}", rig.session()).contains("status"));
    }

    #[test]
    fn with_a_damaged_view_are_shown_as_a_new_one_is() {
        covers!("UX-024", "FS-009");
        let rig = Rig::with_orders();
        let of = |columns: &str, sort: &str, page_size| {
            let mut tab = tab(&rig.connection, "firestore.collection", "orders");
            tab.page_size = page_size;
            tab.view = Some(ViewState {
                view_kind: String::from("table"),
                columns: columns.to_owned(),
                sort: sort.to_owned(),
                filter: None,
                preview: String::new(),
            });
            tab
        };
        let deep = "[".repeat(20_000);
        let odd = r#"[7,{"id":true,"hidden":true},{"field":".."},{"field":"total","width":1e300},{"field":"total","hidden":true}]"#;
        let many = r#"[{"field":"gone","descending":7},{"field":"total"},9]"#;
        let tabs = vec![
            of("", "", Some(0)),
            of(&deep, &deep, Some(9)),
            of(odd, many, Some(1_001)),
            of("{\"id\":true}", "[{\"field\":\"\"}]", Some(u32::MAX)),
        ];
        rig.saves(Panes::Pane { tabs }, None);
        let mut again = rig.started_again();
        let tabs = again.front.workspace.tabs().into_iter();
        let tabs: Vec<TabId> = tabs.map(|tab| tab.id()).collect();
        assert_eq!(tabs.len(), 4);
        assert_eq!(again.asked(), Vec::<String>::new());
        for tab in &tabs {
            assert_eq!(again.front.page_size(*tab), 50, "as the setting says");
            again.read(Reading::Load(*tab));
            assert_eq!(again.ids(*tab).len(), 20);
            assert_eq!(again.drawn(*tab), "/ status to total");
            let collection = again.front.firestore.collection(*tab).unwrap();
            let width = collection.laid().width_of(&field("total"));
            assert!(width.is_none_or(|width| width <= COLUMN_MAX), "{width:?}");
        }
        // None of them goes on being saved with a size that no page can have.
        again.act(Action::PinTab(tabs[0]));
        assert!(again.saved_tabs().iter().all(|tab| tab.page_size.is_none()));
    }

    #[test]
    fn show_their_own_columns_where_none_are_remembered_for_the_place() {
        covers!("UX-024");
        let rig = Rig::with_orders();
        let mut own = tab(&rig.connection, "firestore.collection", "orders");
        own.view = Some(ViewState {
            view_kind: String::from("table"),
            columns: String::from(r#"[{"id":true},{"field":"to","hidden":true}]"#),
            sort: String::from("[]"),
            filter: None,
            preview: String::new(),
        });
        let tabs = vec![own.clone(), own];
        rig.saves(Panes::Pane { tabs }, None);
        let mut again = rig.started_again();
        let tabs = again.front.workspace.tabs().into_iter();
        let tabs: Vec<TabId> = tabs.map(|tab| tab.id()).collect();
        for tab in &tabs {
            again.read(Reading::Load(*tab));
            assert_eq!(again.drawn(*tab), "/ status total");
        }
        // What the user does next is done to them, and is remembered for the place.
        again.arrange(tabs[0], Arrange::Step(field("total"), true));
        for tab in &tabs {
            assert_eq!(again.drawn(*tab), "/ total status");
        }
        let mut third = again.started_again();
        let tab = third.orders_tab();
        third.arrange(tab, Arrange::Reset);
        third.read(Reading::Load(tab));
        assert_eq!(
            third.drawn(tab),
            "/ total status",
            "nothing was there to reset"
        );
        third.arrange(tab, Arrange::Reset);
        assert_eq!(third.drawn(tab), "/ status to total");
        let mut fourth = third.started_again();
        let tab = fourth.orders_tab();
        fourth.read(Reading::Load(tab));
        assert_eq!(fourth.drawn(tab), "/ status to total");
    }

    #[test]
    fn with_more_columns_than_a_record_holds_are_saved_without_them() {
        covers!("UX-024");
        let mut rig = Rig::new();
        let long = |at: usize| format!("{at:03}{}", "n".repeat(900));
        let nothing = serde_json::json!({"nullValue": null});
        let fields: serde_json::Map<_, _> = (0..90).map(|at| (long(at), nothing.clone())).collect();
        rig.put("orders/one", fields.into());
        let tab = rig.open("orders");
        for at in 0..80 {
            rig.arrange(tab, Arrange::Hide(field(&long(at)), true));
        }
        rig.settle();
        let saved = rig.saved_tabs().pop().unwrap();
        assert_eq!(saved.path, "orders", "the tab itself is not lost");
        let view = saved.view.map(|view| view.columns);
        assert_eq!(view.as_deref(), Some("[]"));
    }

    #[test]
    fn of_a_connection_that_is_gone_do_not_come_back() {
        covers!("UX-024");
        let (mut rig, _) = Rig::with_paid_orders();
        let other = rig.add_emulator("demo-other", "There");
        rig.settle();
        rig.act(Action::OpenConnection(other.clone()));
        let params = RemoveParams { connection: other };
        let mut running = rig
            .engine
            .by(Caller::Interface)
            .call_confirming::<Remove>(params, vec![String::from("There")]);
        rig.spawner.run_until_stalled();
        let _ = block_on(running.outcome());
        let again = rig.started_again();
        let tabs = again.front.workspace.tabs().into_iter();
        let of: Vec<_> = tabs
            .map(|tab| tab.visit().place.connection.clone())
            .collect();
        assert_eq!(of, [rig.connection.clone(), rig.connection.clone()]);
    }
}
