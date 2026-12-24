//! The open tabs from one start to the next.

#[cfg(test)]
mod restored_tabs {
    use firecraft_engine::Caller;
    use firecraft_engine::commands::connections::{Remove, RemoveParams};
    use firecraft_engine::commands::view_state::Service;
    use firecraft_engine::commands::view_state::ViewState;
    use firecraft_engine::commands::workspace_session::{
        Focused, Get, GetParams, Panes, Save, SaveParams, SessionView, Tab,
    };
    use firecraft_ports::Table;
    use firecraft_ports::fakes::{FakeKvStore, block_on};
    use firecraft_testkit::covers;

    use super::super::{Action, DataView, LayoutClass, Reading, Rig};
    use crate::app::front::firestore::remember::Returned;
    use crate::app::front::firestore::spot::Spot;
    use crate::app::front::leaving::Leave;
    use crate::app::shell::Destination;
    use crate::app::workspace::model::{Direction, TabId};
    use crate::data_views::editors::Draft;
    use crate::tokens::workspace::{
        RESTORED_SEGMENTS, RESTORED_TABS, RESTORED_TEXT, SESSION_PAUSE, SESSION_TRIES,
        TITLE_CHARACTERS,
    };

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

        /// One wake: what is ready is done, and is followed once.
        fn wakes(&mut self) {
            self.spawner.run_until_stalled();
            self.front.follow();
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
