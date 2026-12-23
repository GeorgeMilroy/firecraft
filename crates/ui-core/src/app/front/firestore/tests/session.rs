//! The open tabs from one start to the next.

#[cfg(test)]
mod restored_tabs {
    use firecraft_engine::Caller;
    use firecraft_engine::commands::connections::{Remove, RemoveParams};
    use firecraft_engine::commands::view_state::Service;
    use firecraft_engine::commands::workspace_session::{
        Focused, Get, GetParams, Panes, Save, SaveParams, SessionView, Tab,
    };
    use firecraft_ports::fakes::block_on;
    use firecraft_testkit::covers;

    use super::super::{Action, Reading, Rig};
    use crate::app::front::firestore::remember::Returned;
    use crate::app::shell::Destination;
    use crate::app::workspace::model::{Direction, TabId};
    use crate::tokens::workspace::{RESTORED_TABS, SESSION_PAUSE, TITLE_CHARACTERS};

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
    fn of_a_damaged_record_are_bounded_and_inert() {
        covers!("UX-024");
        let rig = Rig::with_orders();
        let id = &rig.connection;
        let mut odd = tab(id, "firestore.collection", "orders/\u{202e}//..");
        odd.title = Some("x".repeat(5_000));
        odd.query = Some(u64::MAX);
        let mut tabs = vec![
            tab(id, "firestore.document", "orders"),
            tab(id, "later.type", "somewhere"),
            tab(id, "firestore.collection", &"a".repeat(100_000)),
            odd,
        ];
        tabs.extend((0..RESTORED_TABS).map(|_| tab(id, "firestore.database", "")));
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
        assert_eq!(tabs.len(), RESTORED_TABS);
        assert_eq!(again.asked(), Vec::<String>::new());
        for tab in &tabs[..4] {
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
