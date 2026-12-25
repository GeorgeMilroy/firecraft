//! Tabs and panes with what they hold: their documents, queries, edits and questions.

#[cfg(test)]
mod a_tab {
    use firecraft_engine::commands::connections::{
        AddResource, AddResourceParams, Remove, RemoveParams,
    };
    use firecraft_engine::commands::workspace_session::{Get, GetParams};
    use firecraft_engine::connections::view::ResourceKindName;
    use firecraft_model::firestore::query::FieldOperator;
    use firecraft_ports::fakes::block_on;
    use firecraft_testkit::covers;
    use serde_json::json;

    use super::super::{Action, DataView, LayoutClass, Mood, Reading, Rig};
    use crate::app::front::firestore::document::Section;
    use crate::app::front::firestore::edit::Edit;
    use crate::app::front::firestore::query::form::Operator;
    use crate::app::front::firestore::query::local::LocalFilter;
    use crate::app::front::firestore::remember::Scrolled;
    use crate::app::front::firestore::spot::Spot;
    use crate::app::front::firestore::writing::WriteDeed;
    use crate::app::front::leaving::Leave;
    use crate::app::front::tabs::{Opens, TabQuestion};
    use crate::app::shell::Destination;
    use crate::app::workspace::model::{Area, Direction, TabId};
    use crate::data_views::editors::Draft;

    const EQUAL: Operator = Operator::Compares(FieldOperator::Equal);

    fn text(text: &str) -> Draft {
        Draft::String(text.to_owned())
    }

    impl Rig {
        pub(in super::super) fn focused(&self) -> TabId {
            self.front.workspace.focused_tab().unwrap().id()
        }

        /// What was asked of Firestore, and not only whether an emulator runs.
        pub(in super::super) fn asked(&self) -> Vec<String> {
            let sent = self.network.sent.lock().unwrap();
            let asked = sent.iter().filter(|path| path.starts_with("/v1/"));
            asked.cloned().collect()
        }

        fn tabs(&self) -> Vec<String> {
            let tabs = self.front.workspace.tabs().into_iter();
            tabs.map(|tab| self.front.tab_title(tab.id())).collect()
        }

        /// The orders that are paid, of which there are ten, as JSON.
        pub(in super::super) fn with_paid_orders() -> (Self, TabId) {
            let mut rig = Self::with_orders();
            rig.front
                .set_workspace_area(Area::new(0.0, 0.0, 1_600.0, 900.0));
            let tab = rig.open("orders");
            rig.only(tab, "status", EQUAL, text("paid"));
            rig.read(Reading::Run(tab));
            rig.collection(tab).looks.view = DataView::Json;
            rig.settle();
            rig.forget();
            (rig, tab)
        }

        /// That `tab` has read nothing, and reads the paid orders as JSON once it is loaded.
        pub(in super::super) fn loads_paid_orders(&mut self, tab: TabId) {
            assert!(!self.front.workspace.tab(tab).unwrap().loaded());
            assert!(self.front.firestore.collection(tab).is_none());
            assert_eq!(self.asked(), Vec::<String>::new(), "it was loaded unasked");
            let orders = self.root().at("orders");
            let again = self.front.firestore.runs_again(tab, &orders);
            assert_eq!(again.as_deref(), Some("1 condition"));
            self.read(Reading::Load(tab));
            assert_eq!(self.ids(tab).len(), 10);
            assert_eq!(self.collection(tab).looks.view, DataView::Json);
            self.forget();
        }

        fn unsaved_edits(&self) -> Vec<String> {
            let edits = self.front.firestore.writing.edits().iter();
            let unsaved = edits.filter(|edit| edit.is_unsaved());
            unsaved.map(|edit| edit.path().format()).collect()
        }

        fn answers_leaving(&mut self, answer: Leave) {
            let number = self.front.leaving().expect("nothing is asked").number;
            self.front.answer_leaving(number, answer);
            self.settle();
        }

        /// Opens a document in a tab of its own, and types in it.
        fn types_in(&mut self, path: &str, field: &str) -> TabId {
            let spot = self.root().at(path);
            self.read(Reading::OpenInNewTab(spot.clone()));
            let tab = self.focused();
            let edit = self.edit(tab, &spot);
            self.types(edit, field, text("typed"));
            tab
        }
    }

    #[test]
    fn is_duplicated_with_its_query_and_view_and_reads_nothing() {
        covers!("UX-021", "UX-024");
        let (mut rig, tab) = Rig::with_paid_orders();
        rig.act(Action::DuplicateTab(tab));
        let copy = rig.focused();
        assert_ne!(copy, tab);
        rig.loads_paid_orders(copy);
        // Each has its own query from here on.
        rig.collection(copy).clear_query();
        rig.read(Reading::Run(copy));
        assert_eq!((rig.ids(copy).len(), rig.ids(tab).len()), (20, 10));
    }

    #[test]
    fn is_reopened_with_its_query_and_view_and_reads_nothing() {
        covers!("UX-307", "UX-024");
        let (mut rig, tab) = Rig::with_paid_orders();
        rig.act(Action::RenameTab(tab));
        rig.front.rename_tab("  Paid  ");
        rig.act(Action::CloseTab(tab));
        assert_eq!(rig.front.firestore.kept.len(), 1);
        rig.act(Action::ReopenTab(0));
        let again = rig.focused();
        assert_ne!(again, tab);
        assert_eq!(rig.front.tab_title(again), "Paid");
        rig.loads_paid_orders(again);
        assert!(!rig.front.firestore.kept.keys().any(|(of, _)| *of == tab));
    }

    #[test]
    fn comes_back_to_where_it_was_scrolled_to_once_it_is_read_again() {
        covers!("UX-308");
        let (mut rig, tab) = Rig::with_paid_orders();
        let orders = rig.root().at("orders");
        let at = Scrolled {
            down: 7.5,
            across: 40.0,
        };
        rig.act(Action::CloseTab(tab));
        rig.front.firestore.left_scrolled(tab, orders.clone(), at);
        rig.act(Action::ReopenTab(0));
        let again = rig.focused();
        let taken = |rig: &mut Rig| rig.front.firestore.take_scrolled(again, &orders);
        assert_eq!(taken(&mut rig), None, "nothing is read yet");
        rig.read(Reading::Load(again));
        assert_eq!(taken(&mut rig), Some(at));
        assert_eq!(taken(&mut rig), None, "it is scrolled back once");
        // Other rows begin at their first.
        rig.read(Reading::Clear(again));
        rig.front.firestore.left_scrolled(again, orders.clone(), at);
        rig.read(Reading::Open(orders.clone()));
        assert_eq!(taken(&mut rig), None);
        // Nothing is kept for a tab that cannot come back.
        let gone = TabId::from_raw(99);
        rig.front.firestore.left_scrolled(gone, orders.clone(), at);
        rig.settle();
        assert_eq!(rig.front.firestore.take_scrolled(gone, &orders), None);
    }

    #[test]
    fn keeps_its_order_and_its_page_size_when_it_is_cleared_copied_or_reopened() {
        covers!("UX-021", "UX-308", "FS-009");
        let mut rig = Rig::with_orders();
        let tab = rig.open("orders");
        rig.act(Action::AskPageSize(tab));
        assert_eq!(rig.front.tab_question(), Some(TabQuestion::PageSize(tab)));
        for refused in ["9", "1001", "-20", "2.5", "many"] {
            assert!(rig.front.set_page_size(refused).is_err(), "{refused}");
            assert_eq!(rig.front.firestore.page_size(tab), None);
        }
        assert!(rig.front.tab_question().is_some(), "it goes on asking");
        rig.front.set_page_size("10").unwrap();
        assert_eq!(rig.front.tab_question(), None);
        assert!(!rig.front.firestore.set_page_size(tab, Some(1_001)));
        rig.collection(tab).sort_loaded(Some(("total", true)));
        rig.collection(tab).sort_loaded_too("/", Some(true));

        let is_kept = |rig: &mut Rig, tab: TabId| {
            assert_eq!(rig.front.page_size(tab), 10);
            rig.read(Reading::Load(tab));
            assert_eq!(rig.ids(tab).len(), 10);
            let sort = rig.collection(tab).sort();
            assert_eq!(
                sort,
                [(String::from("total"), true), (String::from("/"), true)]
            );
        };
        rig.read(Reading::Clear(tab));
        is_kept(&mut rig, tab);
        rig.act(Action::DuplicateTab(tab));
        let copy = rig.focused();
        is_kept(&mut rig, copy);
        rig.act(Action::CloseTab(copy));
        rig.act(Action::ReopenTab(0));
        let again = rig.focused();
        is_kept(&mut rig, again);
        // The next page is as long, and a read that failed forgets no order.
        rig.read(Reading::MoreInTab(again));
        assert_eq!(rig.ids(again).len(), 20);
        rig.read(Reading::Clear(again));
        rig.mood(Mood::Refuses);
        rig.read(Reading::Load(again));
        rig.mood(Mood::Answers);
        rig.read(Reading::Again(again));
        let sort = rig.collection(again).sort();
        assert_eq!(
            sort,
            [(String::from("total"), true), (String::from("/"), true)]
        );
        // The rows of another query stand as the server gives them.
        rig.only(again, "status", EQUAL, text("paid"));
        rig.read(Reading::Run(again));
        assert_eq!(rig.collection(again).sort(), []);
    }

    #[test]
    fn of_a_document_comes_back_to_the_part_it_showed() {
        covers!("UX-308");
        let mut rig = Rig::with_orders();
        let spot = rig.root().at("orders/o-1");
        rig.read(Reading::Open(spot));
        let tab = rig.focused();
        rig.front.firestore.document_mut(tab).unwrap().section = Section::Json;
        rig.act(Action::CloseTab(tab));
        rig.act(Action::ReopenTab(0));
        let again = rig.focused();
        rig.read(Reading::Load(again));
        let section = rig.front.firestore.document(again).unwrap().section;
        assert_eq!(section, Section::Json);
    }

    #[test]
    fn has_the_title_that_was_typed_until_it_has_its_own_again() {
        covers!("UX-307");
        let (mut rig, tab) = Rig::with_paid_orders();
        rig.act(Action::RenameTab(tab));
        assert_eq!(rig.front.tab_question(), Some(TabQuestion::Title(tab)));
        // Text that turns the direction of writing is shown as what it is.
        rig.front.rename_tab("gnp\u{202e}.exe");
        assert_eq!(rig.front.tab_question(), None);
        assert!(!rig.front.tab_title(tab).contains('\u{202e}'));
        assert_eq!(rig.front.automatic_title(tab), "orders");
        rig.act(Action::UseAutomaticTitle(tab));
        assert_eq!(rig.front.tab_title(tab), "orders");
        // The question goes with its tab.
        rig.act(Action::RenameTab(tab));
        rig.act(Action::CloseTab(tab));
        assert_eq!(rig.front.tab_question(), None);
    }

    #[test]
    fn new_is_of_the_database_in_front_and_reads_nothing() {
        covers!("UX-020");
        let (mut rig, tab) = Rig::with_paid_orders();
        rig.act(Action::NewTab);
        let new = rig.focused();
        assert_eq!(rig.front.spot_of(new), Some(rig.root()));
        assert_eq!(rig.front.take_opens(), Some(Opens::Path));
        // Go to path is of the database of the new tab.
        rig.front.open_going();
        assert_eq!(rig.front.going().unwrap().within(), Some(&rig.root()));
        rig.front.close_going();
        assert_eq!(rig.front.take_opens(), None);
        assert_eq!(rig.sent(), 0);
        assert_eq!(rig.tabs(), ["Here", "orders", "(default)"]);
        assert!(rig.front.firestore.collection(tab).is_some());

        // The overview names no database: it is chosen first, and nothing opens before.
        let overview = rig.front.workspace.tabs()[0].id();
        rig.act(Action::ShowTab(overview));
        rig.act(Action::NewTab);
        assert_eq!(rig.front.take_opens(), Some(Opens::Databases));
        assert_eq!(rig.tabs().len(), 3);
        rig.act(Action::NewTabAt(rig.root()));
        assert_eq!(rig.tabs().len(), 4);
        assert_eq!(rig.sent(), 0);

        // Without a connection there is nothing to open a tab for.
        let all = rig
            .front
            .workspace
            .tabs()
            .iter()
            .map(|it| it.id())
            .collect();
        rig.act(Action::CloseTabs(all));
        rig.front.active = None;
        rig.act(Action::NewTab);
        assert_eq!(rig.front.take_opens(), Some(Opens::Connections));
        assert!(rig.front.workspace.is_empty());
        assert_eq!(rig.front.destination, Destination::Start);
    }

    #[test]
    fn takes_a_typed_path_or_says_which_part_breaks_which_rule() {
        covers!("FS-007");
        let rig = Rig::with_users(1);
        let here = rig.root().at("users");
        let typed = |text: &str| rig.front.typed_place(&here, text);
        for (text, path) in [
            ("users/ada", "users/ada"),
            ("/users/ada/", "users/ada"),
            ("users/ ada ", "users/ ada "),
            // The whole name, as other tools show it.
            (
                "projects/demo-project/databases/(default)/documents/users/ada",
                "users/ada",
            ),
        ] {
            assert_eq!(typed(text).unwrap(), rig.root().at(path));
        }
        assert_eq!(typed("").unwrap(), rig.root());
        for name in [
            "projects/demo-other/databases/(default)/documents/users/ada",
            "projects/demo-project/databases/elsewhere/documents/users/ada",
        ] {
            let said = typed(name).unwrap_err();
            assert!(said.starts_with("This is a name in the "), "{said}");
        }
        let long = format!("users/{}", "a".repeat(7_000));
        for text in ["users//x", "users/..", "users/__x__", long.as_str()] {
            let said = typed(text).unwrap_err();
            assert!(said.contains("navigation.path_invalid"), "{said}");
            assert!(said.contains("Segment 2") || text.len() > 6_000, "{said}");
            assert!(said.len() < 300, "{said}");
        }
    }

    #[test]
    fn lets_go_of_its_results_and_keeps_its_query_and_view() {
        covers!("UX-024");
        let (mut rig, tab) = Rig::with_paid_orders();
        rig.read(Reading::Clear(tab));
        rig.loads_paid_orders(tab);
        // A page that is on its way when the results are cleared has nowhere to land.
        rig.ask(Reading::Refresh(tab));
        rig.ask(Reading::Clear(tab));
        rig.settle();
        assert!(rig.front.firestore.collection(tab).is_none());
        assert!(!rig.front.workspace.tab(tab).unwrap().loaded());
    }

    /// Filters the loaded rows of `tab` for `text`, and gives how many pass.
    fn filters(rig: &mut Rig, tab: TabId, text: &str) -> usize {
        let (settings, _) = rig.front.display();
        let time = std::sync::Arc::new(firecraft_ports::fakes::FakeTimeFormat::default());
        let display = (settings, crate::dates::SystemTime::new(time));
        let edition = firecraft_model::firestore::Edition::Standard;
        let set = |filter: &mut LocalFilter| filter.set_text(text);
        rig.collection(tab).change_filter(set, display, edition);
        rig.collection(tab).passes().unwrap().len()
    }

    #[test]
    fn keeps_its_local_filter_until_it_shows_another_database_or_connection() {
        covers!("UX-021", "UX-023", "UX-309");
        let (mut rig, tab) = Rig::with_paid_orders();
        let there = rig.add_emulator("demo-other", "There");
        rig.settle();
        assert_eq!(filters(&mut rig, tab, "o04"), 1);
        let passes = |rig: &mut Rig, tab: TabId, how: &str| {
            assert!(!rig.front.workspace.tab(tab).unwrap().loaded(), "{how}");
            rig.read(Reading::Load(tab));
            let collection = rig.collection(tab);
            let text = collection.filter().text().to_owned();
            (text, collection.passes().map(|it| it.len()))
        };
        let kept = (String::from("o04"), Some(1));
        rig.read(Reading::Clear(tab));
        assert_eq!(passes(&mut rig, tab, "clear"), kept);
        rig.act(Action::DuplicateTab(tab));
        let copy = rig.focused();
        assert_eq!(passes(&mut rig, copy, "duplicate"), kept);
        rig.act(Action::CloseTab(copy));
        rig.act(Action::ReopenTab(0));
        let copy = rig.focused();
        assert_eq!(passes(&mut rig, copy, "reopen"), kept);
        rig.read(Reading::Open(rig.root().at("orders/o01")));
        rig.read(Reading::Back(copy));
        assert_eq!(passes(&mut rig, copy, "back"), kept);
        rig.read(Reading::Forward(copy));
        rig.read(Reading::Back(copy));

        // The session holds none of it.
        rig.settle();
        let saved = rig.call::<Get>(GetParams {}).session.unwrap();
        let saved = serde_json::to_string(&saved).unwrap();
        assert!(
            saved.contains("orders") && !saved.contains("o04"),
            "{saved}"
        );

        rig.act(Action::SetDatabase(copy, String::from("reports")));
        assert_eq!(passes(&mut rig, copy, "database"), (String::new(), None));
        rig.act(Action::SetConnection(tab, there));
        assert_eq!(passes(&mut rig, tab, "connection"), (String::new(), None));
    }

    #[test]
    fn does_not_go_back_to_a_connection_that_was_removed() {
        covers!("UX-023", "UX-309");
        let (mut rig, tab) = Rig::with_paid_orders();
        let there = rig.add_emulator("demo-other", "There");
        rig.settle();
        // It shows a place of the first connection, and then one of the other.
        rig.read(Reading::Open(rig.root().at("orders/o01")));
        rig.act(Action::SetConnection(tab, there.clone()));
        rig.read(Reading::Open(
            Spot::database(&there, "(default)").at("orders/o02"),
        ));
        let state = |rig: &Rig| rig.front.workspace.tab(tab).unwrap().history_len();
        assert_eq!(state(&rig), 3);
        assert_eq!(rig.front.firestore.kept.len(), 1);
        // Another tab, whose connection the history of this one does not name, keeps its own.
        let params = RemoveParams {
            connection: rig.connection.clone(),
        };
        let engine = rig.engine.by(firecraft_engine::Caller::Interface);
        let mut running = engine.call_confirming::<Remove>(params, vec![String::from("Here")]);
        rig.spawner.run_until_stalled();
        let _ = block_on(running.outcome());
        rig.settle();
        assert_eq!(state(&rig), 2, "it goes back to what is gone");
        assert!(rig.front.firestore.kept.is_empty(), "its query is kept");
        rig.read(Reading::Back(tab));
        assert_eq!(rig.front.spot_of(tab).unwrap().connection, there);
        assert!(!rig.front.workspace.tab(tab).unwrap().can_go_back());
    }

    #[test]
    fn of_an_overview_asks_nothing_of_the_connection_it_changes_to() {
        covers!("UX-309");
        let (mut rig, tab) = Rig::with_paid_orders();
        let there = rig.add_emulator("demo-other", "There");
        rig.settle();
        let overview = rig.front.workspace.tabs()[0].id();
        rig.act(Action::ShowTab(overview));
        rig.forget();
        rig.act(Action::SetConnection(overview, there.clone()));
        assert_eq!(rig.front.active().unwrap().id, there);
        assert_eq!(rig.sent(), 0);
        // Nor when the user only looks at it, or at a copy.
        rig.act(Action::ShowTab(tab));
        rig.forget();
        rig.act(Action::ShowTab(overview));
        rig.act(Action::DuplicateTab(overview));
        assert_eq!(rig.sent(), 0);
        // Opening the connection does ask whether its emulators run.
        rig.act(Action::OpenConnection(there));
        assert!(rig.sent() > 0);
    }

    #[test]
    fn goes_back_and_forward_and_asks_only_where_something_would_be_lost() {
        covers!("UX-023", "UX-365");
        let (mut rig, tab, spot) = Rig::with_alice();
        let bob = rig.root().at("users/bob");
        rig.read(Reading::Open(bob.clone()));
        let edit = rig.edit(tab, &bob);
        rig.types(edit, "name", text("Bobby"));
        // There is nothing ahead: nothing is left, and nothing is asked.
        rig.read(Reading::Forward(tab));
        assert!(rig.front.leaving().is_none());
        rig.read(Reading::Back(tab));
        assert_eq!(rig.front.left_behind()[0].path, "users/bob");
        rig.answers_leaving(Leave::Stay);
        assert_eq!(rig.front.spot_of(tab), Some(bob));
        rig.read(Reading::Back(tab));
        rig.answers_leaving(Leave::Discard);
        assert_eq!(rig.front.spot_of(tab), Some(spot.clone()));
        let edit = {
            rig.read(Reading::Load(tab));
            rig.edit(tab, &spot)
        };
        rig.types(edit, "name", text("Alicia"));
        rig.read(Reading::Back(tab));
        assert!(rig.front.leaving().is_none());
        rig.read(Reading::Forward(tab));
        assert_eq!(rig.front.left_behind().len(), 1);
    }

    #[test]
    fn is_closed_with_the_others_that_were_named_and_no_later_ones() {
        covers!("UX-021", "UX-365");
        let (mut rig, first, _) = Rig::with_alice();
        rig.put("users/carol", json!({"name": {"stringValue": "Carol"}}));
        rig.put("users/dave", json!({"name": {"stringValue": "Dave"}}));
        let second = rig.types_in("users/bob", "name");
        rig.act(Action::CloseOtherTabs(first));
        let named: Vec<_> = rig
            .front
            .left_behind()
            .into_iter()
            .map(|it| it.path)
            .collect();
        assert_eq!(named, ["users/bob"]);
        // While the question is open a tab with another edit comes.
        let third = rig.types_in("users/carol", "name");
        let number = rig.front.leaving().unwrap().number;
        rig.front.answer_leaving(number, Leave::Discard);
        rig.settle();
        assert!(rig.front.workspace.tab(second).is_none());
        assert!(rig.front.workspace.tab(third).is_some(), "it was not named");
        assert_eq!(rig.unsaved_edits(), ["users/carol"]);
    }

    #[test]
    fn is_asked_about_again_when_something_was_typed_meanwhile() {
        covers!("UX-365");
        let (mut rig, first, _) = Rig::with_alice();
        rig.put("users/carol", json!({"name": {"stringValue": "Carol"}}));
        let second = rig.types_in("users/bob", "name");
        let carol = rig.root().at("users/carol");
        rig.read(Reading::OpenInNewTab(carol.clone()));
        let third = rig.focused();
        rig.act(Action::CloseOtherTabs(first));
        assert_eq!(rig.front.left_behind().len(), 1);
        // The third tab, which goes too, gets an edit before the answer.
        let edit = rig.edit(third, &carol);
        rig.types(edit, "name", text("Caroline"));
        rig.answers_leaving(Leave::Discard);
        let open = |rig: &Rig, tab| rig.front.workspace.tab(tab).is_some();
        assert!(open(&rig, second) && open(&rig, third));
        assert_eq!(rig.front.left_behind()[0].path, "users/carol");
        rig.answers_leaving(Leave::Discard);
        assert!(!open(&rig, second) && !open(&rig, third) && open(&rig, first));
    }

    #[test]
    fn shows_another_connection_with_nothing_of_the_old_one() {
        covers!("UX-309");
        let (mut rig, tab) = Rig::with_paid_orders();
        let there = rig.add_emulator("demo-other", "There");
        rig.settle();
        rig.collection(tab).select([0, 1], Some(0));
        // A page of the old connection is on its way.
        rig.ask(Reading::Refresh(tab));
        rig.act(Action::SetConnection(tab, there.clone()));
        let orders = Spot::database(&there, "(default)").at("orders");
        assert_eq!(rig.front.spot_of(tab), Some(orders.clone()));
        assert_eq!(rig.front.active().unwrap().id, there);
        assert!(rig.front.firestore.collection(tab).is_none());
        rig.forget();
        rig.settle();
        assert_eq!(rig.asked(), Vec::<String>::new());
        let again = rig.front.firestore.runs_again(tab, &orders);
        assert_eq!(again.as_deref(), Some("1 condition"));
        rig.read(Reading::Load(tab));
        let sent = rig.network.sent.lock().unwrap().clone();
        assert!(
            sent.iter().all(|path| path.contains("/demo-other/")),
            "{sent:?}"
        );
        assert!(rig.collection(tab).selected().is_empty());
        assert!(rig.collection(tab).answered().is_none());
    }

    #[test]
    fn that_goes_back_to_a_connection_keeps_what_it_showed_and_not_what_was_there_before() {
        covers!("UX-309");
        for database in [false, true] {
            let (mut rig, tab) = Rig::with_paid_orders();
            let here = rig.connection.clone();
            let there = rig.add_emulator("demo-other", "There");
            rig.settle();
            rig.put_in("other", "orders/x1");
            let _ = rig.open("users");
            let goes = |rig: &mut Rig, back: bool| {
                rig.act(match (database, back) {
                    (true, true) => Action::SetDatabase(tab, String::from("(default)")),
                    (true, false) => Action::SetDatabase(tab, String::from("other")),
                    (false, true) => Action::SetConnection(tab, here.clone()),
                    (false, false) => Action::SetConnection(tab, there.clone()),
                });
            };
            goes(&mut rig, false);
            rig.read(Reading::Load(tab));
            let orders = rig.front.spot_of(tab).unwrap().at("orders");
            rig.read(Reading::Open(orders));
            assert_eq!(rig.focused(), tab);
            assert_eq!(rig.collection(tab).looks.view, DataView::Table);
            goes(&mut rig, true);
            let orders = rig.root().at("orders");
            assert_eq!(rig.front.spot_of(tab), Some(orders.clone()));
            assert_eq!(rig.front.firestore.runs_again(tab, &orders), None);
            rig.read(Reading::Load(tab));
            assert_eq!(rig.ids(tab).len(), 20, "another query is back");
            assert_eq!(rig.collection(tab).looks.view, DataView::Table);
        }
    }

    #[test]
    fn with_an_edit_or_a_question_does_not_take_it_to_another_connection() {
        covers!("UX-309", "UX-365");
        let (mut rig, tab, spot) = Rig::with_alice();
        let there = rig.add_emulator("demo-other", "There");
        rig.settle();
        let edit = rig.edit(tab, &spot);
        rig.types(edit, "name", text("Alicia"));
        rig.act(Action::SetConnection(tab, there.clone()));
        assert_eq!(rig.front.left_behind().len(), 1);
        assert_eq!(rig.front.spot_of(tab), Some(spot.clone()));
        rig.answers_leaving(Leave::Discard);
        assert_eq!(rig.front.spot_of(tab).unwrap().connection, there);
        assert!(rig.front.firestore.writing.edits().is_empty());
        rig.read(Reading::Load(tab));
        assert_eq!(
            rig.front.firestore.document(tab).unwrap().this().project(),
            "demo-other"
        );
        // One that is only being read for editing does not begin there either.
        rig.act(Action::SetConnection(tab, rig.connection.clone()));
        rig.read(Reading::Load(tab));
        rig.ask(Reading::Write(WriteDeed::Edit(tab, spot)));
        rig.act(Action::SetConnection(tab, there));
        assert!(rig.front.firestore.writing.edits().is_empty());
    }

    #[test]
    fn offers_the_databases_that_its_connection_is_known_to_have() {
        covers!("UX-309");
        let (mut rig, tab) = Rig::with_paid_orders();
        let there = rig.add_emulator("demo-other", "There");
        for name in ["reports", "archive"] {
            rig.call::<AddResource>(AddResourceParams {
                connection: there.clone(),
                kind: ResourceKindName::FirestoreDatabase,
                name: name.to_owned(),
            });
        }
        rig.put_in("reports", "orders/one");
        rig.settle();
        rig.act(Action::SetDatabase(tab, String::from("sales")));
        rig.act(Action::SetConnection(tab, there));
        let spot = rig.front.spot_of(tab).unwrap();
        assert_eq!(spot.database, "sales");
        let offered = rig.front.other_databases(&spot).unwrap();
        assert_eq!(offered, ["(default)", "archive", "reports"]);
        rig.act(Action::SetDatabase(tab, String::from("reports")));
        let spot = rig.front.spot_of(tab).unwrap();
        assert_eq!(
            (spot.path(), rig.front.other_databases(&spot)),
            (Some("orders"), None)
        );
        assert_eq!(rig.asked(), Vec::<String>::new());
    }

    #[test]
    fn can_change_to_the_connections_of_its_project_first() {
        covers!("UX-309");
        let (mut rig, tab) = Rig::with_paid_orders();
        let other = rig.add_emulator("demo-other", "There");
        let same = rig.add_emulator("demo-project", "Same");
        rig.settle();
        let offered = rig.front.connections_for(tab);
        let ids: Vec<_> = offered.iter().map(|it| it.view.id.clone()).collect();
        assert_eq!(ids, [same, other]);
        assert!(offered[0].same_project && !offered[1].same_project);
    }

    // ----- panes --------------------------------------------------------------------------------

    #[test]
    fn is_split_with_its_query_as_far_as_there_is_room() {
        covers!("UX-022");
        let (mut rig, tab) = Rig::with_paid_orders();
        rig.act(Action::Split(tab, Direction::Right));
        let right = rig.focused();
        rig.loads_paid_orders(right);
        assert_eq!(rig.front.tabs_in_view(LayoutClass::Expanded), [tab, right]);
        // One at a time where the window is too narrow, the one in the focused pane.
        assert_eq!(rig.front.tabs_in_view(LayoutClass::Compact), [right]);
        let why = |rig: &Rig, class| rig.front.why_not_split(right, Direction::Below, class);
        assert_eq!(why(&rig, LayoutClass::Expanded), None);
        assert!(why(&rig, LayoutClass::Compact).unwrap().contains("narrow"));
        rig.front
            .set_workspace_area(Area::new(0.0, 0.0, 479.0, 900.0));
        assert_eq!(rig.front.tabs_in_view(LayoutClass::Medium), [right]);
        rig.act(Action::Split(right, Direction::Right));
        assert_eq!(rig.front.workspace.pane_count(), 2, "there is no room");
        rig.front
            .set_workspace_area(Area::new(0.0, 0.0, 1_600.0, 900.0));
        for direction in [Direction::Below, Direction::Below, Direction::Right] {
            rig.act(Action::Split(rig.focused(), direction));
        }
        assert_eq!(rig.front.workspace.pane_count(), 4);
        assert!(why(&rig, LayoutClass::Expanded).unwrap().contains("four"));
        rig.act(Action::OpenSettings(None));
        assert!(rig.front.tabs_in_view(LayoutClass::Expanded).is_empty());
    }

    #[test]
    fn of_the_same_collection_in_two_panes_has_its_own_rows_selection_and_question() {
        covers!("UX-022");
        let (mut rig, left) = Rig::with_paid_orders();
        rig.act(Action::Split(left, Direction::Right));
        let right = rig.focused();
        rig.read(Reading::Load(right));
        rig.collection(left).select([0, 1, 2], Some(0));
        assert!(rig.collection(right).selected().is_empty());
        // A refused read of one says nothing of the other.
        rig.mood(Mood::Refuses);
        rig.read(Reading::Refresh(right));
        assert!(rig.why(right).is_some() && rig.why(left).is_none());
        rig.mood(Mood::Answers);
        // The question before a large read is asked for the tab that would read.
        rig.set("safety.large_read_items", 10);
        rig.collection(right).clear_query();
        rig.read(Reading::Run(right));
        assert!(rig.front.firestore.question(Some(right)).is_some());
        assert!(rig.front.firestore.question(Some(left)).is_none());
        rig.no(right);
        assert_eq!(rig.ids(left).len(), 10);
    }

    #[test]
    fn keeps_its_edit_when_the_same_document_is_open_in_another_pane() {
        covers!("UX-022", "UX-365");
        let (mut rig, left, spot) = Rig::with_alice();
        rig.front
            .set_workspace_area(Area::new(0.0, 0.0, 1_600.0, 900.0));
        let edit = rig.edit(left, &spot);
        rig.types(edit, "name", text("Alicia"));
        rig.act(Action::Split(left, Direction::Right));
        let right = rig.focused();
        rig.read(Reading::Load(right));
        // The other tab goes without a question: the edit is not its own.
        rig.act(Action::CloseTab(right));
        assert!(rig.front.leaving().is_none());
        assert_eq!(rig.front.workspace.pane_count(), 1);
        let edits = rig.front.firestore.writing.edits();
        assert!(edits.iter().all(|edit| edit.tab == left) && edits.iter().any(Edit::is_unsaved));
        rig.act(Action::CloseTab(left));
        assert_eq!(rig.front.left_behind().len(), 1);
    }
}
