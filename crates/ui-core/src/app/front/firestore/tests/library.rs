//! The runs that are kept, the saved queries, and what a query asks for before it runs.

#[cfg(test)]
mod kept_queries {
    use firecraft_engine::Caller;
    use firecraft_engine::commands::connections::{
        AddEmulator, AddEmulatorParams, Remove, RemoveParams,
    };
    use firecraft_engine::commands::query_history;
    use firecraft_engine::commands::saved_queries::{
        self, DatabaseParams, SavedQueryView, ScopeParams,
    };
    use firecraft_model::firestore::query::{FieldOperator, WhenEmpty};
    use firecraft_model::firestore::{Edition, Kind};
    use firecraft_testkit::covers;
    use serde_json::json;

    use super::super::{Reading, Rig, SECRET};
    use crate::app::front::firestore::asking::{Asks, Then};
    use crate::app::front::firestore::library::{
        Doomed, LibraryDeed, Naming, Part, Reach, Runs, Saving, has_place,
    };
    use crate::app::front::firestore::query::Mode;
    use crate::app::front::firestore::query::form::{Compared, Form, Operator};
    use crate::app::front::firestore::spot::Spot;
    use crate::app::view::Load;
    use crate::app::workspace::model::TabId;
    use crate::data_views::editors::Draft;

    const EQUAL: Operator = Operator::Compares(FieldOperator::Equal);
    const IN: Operator = Operator::Compares(FieldOperator::In);

    fn text(text: &str) -> Draft {
        Draft::String(text.to_owned())
    }

    impl Rig {
        fn deed(&mut self, deed: LibraryDeed) {
            self.read(Reading::Library(deed));
        }

        fn runs(&self) -> &Runs {
            let library = &self.front.firestore.library;
            match library.runs(&self.connection, "(default)") {
                Some(Load::Ready(runs)) => runs,
                _ => panic!("the runs are not read"),
            }
        }

        fn front_tab(&self) -> TabId {
            self.front.firestore_tab().unwrap().0
        }

        fn fields(&mut self, tab: TabId) -> Vec<String> {
            let form = self.collection(tab).builder.form();
            form.conditions()
                .iter()
                .map(|it| it.field.clone())
                .collect()
        }

        fn saving(&mut self) -> &mut Saving {
            self.front.firestore.library.saving.as_mut().unwrap()
        }

        /// Saves what is written in `tab` as `name`.
        fn save(&mut self, tab: TabId, name: &str, folder: &str) {
            self.deed(LibraryDeed::Name(Naming::Written(tab)));
            self.saving().change(|form| {
                name.clone_into(&mut form.name);
                folder.clone_into(&mut form.folder);
            });
            self.read(Reading::Save { replace: false });
        }

        fn saved(&self) -> Vec<SavedQueryView> {
            let saved = self.front.firestore.library.saved().unwrap();
            saved.ready().unwrap().queries.clone()
        }

        /// Runs a condition on the status in the tab.
        fn run_status(&mut self, tab: TabId, status: &str) {
            self.collection(tab).builder.clear();
            self.only(tab, "status", EQUAL, text(status));
            self.read(Reading::Run(tab));
        }
    }

    #[test]
    fn the_runs_of_a_database_are_listed_newest_first_and_open_without_a_request() {
        covers!("FS-055");
        let mut rig = Rig::with_orders();
        let tab = rig.open("orders");
        assert!(
            rig.front
                .firestore
                .library
                .runs(&rig.connection, "(default)")
                .is_none()
        );
        rig.run_status(tab, "paid");
        rig.run_status(tab, "open");
        rig.forget();
        rig.read(Reading::ShowRuns(tab, true));
        assert_eq!((rig.runs().runs.len(), rig.sent()), (2, 0));
        assert!(rig.runs().runs[0].entry > rig.runs().runs[1].entry);
        assert_eq!(rig.runs().runs[0].path, "orders");
        // Another run is there without asking.
        rig.run_status(tab, "gone");
        assert_eq!(rig.runs().runs.len(), 3);
        // The same once more is the same entry.
        rig.read(Reading::Run(tab));
        assert_eq!(rig.runs().runs.len(), 3);

        rig.forget();
        let first = rig.runs().runs[2].entry;
        rig.deed(LibraryDeed::OpenRun {
            entry: first,
            run: false,
        });
        assert_eq!((rig.front_tab(), rig.sent()), (tab, 0));
        let conditions = rig.collection(tab).builder.form().conditions();
        assert_eq!(conditions[0].compared.draft(), Some(&text("paid")));
        assert!(!rig.collection(tab).looks.runs, "the builder shows it");
        rig.deed(LibraryDeed::OpenRun {
            entry: first,
            run: true,
        });
        assert_eq!((rig.ids(tab).len(), rig.sent()), (10, 1));
    }

    #[test]
    fn a_run_never_takes_the_place_of_what_the_user_wrote() {
        covers!("FS-055", "UX-023");
        let mut rig = Rig::with_orders();
        let tab = rig.open("orders");
        rig.run_status(tab, "paid");
        rig.read(Reading::ShowRuns(tab, true));
        let entry = rig.runs().runs[0].entry;
        rig.only(tab, "half", EQUAL, text(""));
        rig.forget();
        rig.deed(LibraryDeed::OpenRun { entry, run: false });
        let there = rig.front_tab();
        assert_ne!(there, tab);
        assert_eq!(rig.fields(tab), ["status", "half"]);
        assert_eq!(rig.fields(there), ["status"]);
        let opened = rig.collection(there);
        assert!(!opened.is_read() && !opened.is_loading());
        assert_eq!(rig.sent(), 0);
        rig.read(Reading::Run(there));
        assert_eq!(rig.ids(there).len(), 10);
    }

    #[test]
    fn a_run_is_deleted_and_the_history_cleared_once_it_was_confirmed() {
        covers!("FS-055", "SEC-124");
        let mut rig = Rig::with_orders();
        let tab = rig.open("orders");
        for status in ["paid", "open", "gone"] {
            rig.run_status(tab, status);
        }
        rig.read(Reading::ShowRuns(tab, true));
        let entry = rig.runs().runs[1].entry;
        rig.deed(LibraryDeed::Delete(Doomed::Run(entry)));
        rig.read(Reading::Delete(false));
        assert_eq!(rig.runs().runs.len(), 3);
        rig.deed(LibraryDeed::Delete(Doomed::Run(entry)));
        rig.read(Reading::Delete(true));
        let problem = rig.front.firestore.library.problem.as_ref();
        assert!(problem.is_none(), "{problem:?}");
        assert_eq!(rig.runs().runs.len(), 2);
        assert!(rig.runs().runs.iter().all(|run| run.entry != entry));

        rig.deed(LibraryDeed::Delete(Doomed::History(Some(
            rig.connection.clone(),
        ))));
        let removing = rig.front.firestore.library.removing.as_ref().unwrap();
        assert_eq!(removing.count, Some(2));
        rig.read(Reading::Delete(true));
        assert!(rig.runs().runs.is_empty());
        assert!(rig.front.firestore.library.done.is_some());
    }

    #[test]
    fn a_query_is_saved_opened_changed_renamed_copied_and_deleted() {
        covers!("FS-056");
        let mut rig = Rig::with_orders();
        let tab = rig.open("orders");
        rig.only(tab, "status", EQUAL, text("paid"));
        rig.forget();
        rig.save(tab, "Paid orders", "Shop/Daily");
        assert!(rig.front.firestore.library.saving.is_none());
        let saved = rig.saved();
        assert_eq!(
            (&*saved[0].name, &*saved[0].folder),
            ("Paid orders", "Shop/Daily")
        );
        assert_eq!(rig.collection(tab).origin().unwrap().name, "Paid orders");
        let edition = rig.front.firestore.edition_in(tab);
        assert!(!rig.collection(tab).is_unsaved(edition));

        // Changed, and written over the saved one.
        rig.change(tab, |form| form.limit = String::from("3"));
        assert!(rig.collection(tab).is_unsaved(edition));
        rig.deed(LibraryDeed::SaveChanges(tab));
        assert!(!rig.collection(tab).is_unsaved(edition));

        let id = saved[0].id.clone();
        rig.deed(LibraryDeed::Name(Naming::Rename(id.clone())));
        rig.saving()
            .change(|form| form.name = String::from("Three paid"));
        rig.read(Reading::Save { replace: false });
        rig.deed(LibraryDeed::Name(Naming::Copy(id.clone())));
        assert_eq!(rig.saving().name, "Three paid (copy)");
        rig.read(Reading::Save { replace: false });
        assert_eq!(rig.saved().len(), 2);
        rig.deed(LibraryDeed::Name(Naming::Folder(String::from("Shop"))));
        rig.saving()
            .change(|form| form.folder = String::from("Old"));
        rig.read(Reading::Save { replace: false });
        assert!(rig.saved().iter().all(|it| it.folder == "Old/Daily"));

        // It is opened as it was changed, in the tab whose query is saved.
        assert_eq!(rig.sent(), 0);
        rig.deed(LibraryDeed::OpenSaved {
            id: id.clone(),
            run: false,
        });
        assert_eq!((rig.front_tab(), rig.sent()), (tab, 0));
        assert_eq!(rig.collection(tab).builder.form().limit, "3");
        rig.deed(LibraryDeed::OpenSaved {
            id: id.clone(),
            run: true,
        });
        assert_eq!((rig.ids(tab).len(), rig.sent()), (3, 1));

        rig.deed(LibraryDeed::Delete(Doomed::Saved(id)));
        rig.read(Reading::Delete(true));
        assert_eq!(rig.saved().len(), 1);
        rig.deed(LibraryDeed::Delete(Doomed::Folder(String::from("Old"))));
        let removing = rig.front.firestore.library.removing.as_ref().unwrap();
        assert_eq!(removing.count, Some(1));
        rig.read(Reading::Delete(true));
        assert!(rig.saved().is_empty());
    }

    #[test]
    fn a_name_that_is_taken_or_refused_keeps_what_was_typed() {
        covers!("FS-056");
        let mut rig = Rig::with_orders();
        let tab = rig.open("orders");
        rig.only(tab, "status", EQUAL, text("paid"));
        rig.save(tab, "Paid", "");
        let id = rig.saved()[0].id.clone();
        rig.change(tab, |form| form.limit = String::from("1"));
        rig.save(tab, "Paid", "Shop");
        let form = rig.saving();
        assert!(form.taken);
        assert_eq!(form.problem.as_ref().unwrap().0, Part::Name);
        assert_eq!((&*form.name, &*form.folder), ("Paid", "Shop"));
        rig.read(Reading::Save { replace: true });
        assert_eq!((rig.saved().len(), &rig.saved()[0].id), (1, &id));

        for (name, folder, part) in [
            ("  ", "", Part::Name),
            ("a\u{202e}b", "", Part::Name),
            ("New", "a//b", Part::Folder),
            ("New", "1/2/3/4/5/6/7/8/9", Part::Folder),
        ] {
            rig.save(tab, name, folder);
            let form = rig.saving();
            assert_eq!(form.problem.as_ref().unwrap().0, part);
            assert_eq!(
                (&*form.name, &*form.folder, form.taken),
                (name, folder, false)
            );
            // What is wrong is gone as soon as it is mended.
            form.change(|form| form.name.push('x'));
            assert!(form.problem.is_none());
        }
        assert_eq!(rig.saved().len(), 1);
    }

    #[test]
    fn the_scope_says_where_a_saved_query_runs() {
        covers!("FS-056", "FS-303");
        let mut rig = Rig::with_orders();
        rig.put_in("other", "orders/one");
        let there = Spot::database(&rig.connection, "other");
        rig.read(Reading::Open(there.at("orders")));
        let tab = rig.front_tab();
        rig.change(tab, |form| form.limit = String::from("5"));
        for reach in [Reach::Database, Reach::Connection, Reach::All] {
            rig.deed(LibraryDeed::Name(Naming::Written(tab)));
            rig.saving().change(|form| {
                form.name = String::from("Five");
                form.reach = reach;
            });
            rig.read(Reading::Save { replace: false });
            assert!(
                rig.front.firestore.library.saving.is_none(),
                "one name in each scope"
            );
        }
        let _ = rig.open("orders");
        for saved in rig.saved() {
            rig.forget();
            rig.deed(LibraryDeed::OpenSaved {
                id: saved.id,
                run: false,
            });
            let (_, spot) = rig.front.firestore_tab().unwrap();
            // Only the one of a single database leaves the database that is shown.
            assert_eq!(spot.path(), Some("orders"));
            let of_one = matches!(saved.scope, saved_queries::ScopeView::Databases(_));
            assert_eq!(spot.database == "other", of_one);
            assert_eq!(rig.sent(), 0);
            let _ = rig.open("orders");
        }
    }

    #[test]
    fn a_query_is_saved_for_the_databases_that_are_chosen() {
        covers!("FS-056", "FS-212");
        let (mut rig, tab) = Rig::with_two_databases(3, 3);
        let connection = rig.connection.clone();
        rig.knows_other(&connection);
        let second = rig.add_emulator("second-project", "Second");
        rig.settle();
        rig.forget();
        let choose = |rig: &mut Rig, wanted: &[(&str, &str)]| {
            rig.saving().change(|form| {
                form.reach = Reach::Databases;
                let (listed, _) = form.databases.listed();
                let all: Vec<_> = listed
                    .iter()
                    .map(|(at, it)| (*at, wanted.contains(&(&it.connection, &it.database))))
                    .collect();
                for (at, chosen) in all {
                    form.databases.choose(at, chosen);
                }
            });
        };
        rig.deed(LibraryDeed::Name(Naming::Written(tab)));
        rig.saving().change(|form| form.name = String::from("Both"));
        // The database of the tab is chosen at first, and stands before the others.
        let (listed, more) = rig.saving().databases.listed();
        let first = &listed[0].1;
        assert_eq!(
            (&*first.connection, &*first.database),
            (&*connection, "(default)")
        );
        assert_eq!(
            (listed.iter().filter(|it| it.1.chosen).count(), more),
            (1, 0)
        );
        // None is no scope, and it is said at them.
        choose(&mut rig, &[]);
        rig.read(Reading::Save { replace: false });
        let problem = rig.saving().problem.as_ref().map(|it| it.0);
        assert_eq!(problem, Some(Part::Databases));
        assert!(rig.saved().is_empty());
        let wanted = [(&*connection, "other"), (&*second, "(default)")];
        choose(&mut rig, &wanted);
        assert!(rig.saving().problem.is_none(), "it is mended");
        rig.read(Reading::Save { replace: false });
        assert!(rig.front.firestore.library.saving.is_none());
        let scope_of = |rig: &Rig, name: &str| {
            let saved = rig.saved().into_iter().find(|it| it.name == name).unwrap();
            let saved_queries::ScopeView::Databases(scope) = saved.scope else {
                panic!("it is saved for databases");
            };
            let of = scope.into_iter().map(|it| (it.connection, it.database));
            of.collect::<Vec<_>>()
        };
        let named =
            |(connection, database): (&str, &str)| (connection.to_owned(), database.to_owned());
        let mut scope = scope_of(&rig, "Both");
        scope.sort();
        let mut expected = wanted.map(named).to_vec();
        expected.sort();
        assert_eq!(scope, expected);
        // A run names the database it was in, and may be saved for another one alone.
        rig.run_status(tab, "paid");
        rig.read(Reading::ShowRuns(tab, true));
        let entry = rig.runs().runs[0].entry;
        rig.forget();
        rig.deed(LibraryDeed::Name(Naming::Run(entry)));
        rig.saving()
            .change(|form| form.name = String::from("There"));
        choose(&mut rig, &[(&connection, "other")]);
        rig.read(Reading::Save { replace: false });
        assert_eq!(scope_of(&rig, "There"), [named((&connection, "other"))]);
        assert_eq!(rig.sent(), 0);
    }

    #[test]
    fn a_query_of_every_connection_opens_on_the_database_in_front() {
        covers!("FS-056");
        let mut rig = Rig::with_orders();
        let params = saved_queries::SaveParams {
            name: Some(String::from("Any")),
            scope: Some(ScopeParams::All),
            query: Some(
                json!({"firecraft": "query", "formatVersion": 1, "parent": "",
                "structuredQuery": {"from": [{"collectionId": "orders"}], "limit": 2}}),
            ),
            ..Default::default()
        };
        let id = rig.call::<saved_queries::Save>(params).id;
        rig.call::<AddEmulator>(AddEmulatorParams {
            project_id: Some(String::from("second-project")),
            name: Some(String::from("Second")),
            firestore: Some(String::from("127.0.0.1:8081")),
            ..Default::default()
        });
        rig.settle();
        let there = Spot::database(&rig.connection, "other");
        rig.read(Reading::Open(there.at("users")));
        rig.deed(LibraryDeed::OpenSaved { id, run: false });
        let (_, spot) = rig.front.firestore_tab().unwrap();
        assert_eq!(spot, there.at("orders"));
    }

    #[test]
    fn what_a_condition_asks_for_is_declared_in_the_builder() {
        covers!("FS-208", "FS-057");
        let mut rig = Rig::with_orders();
        let tab = rig.open("orders");
        rig.only(tab, "status", EQUAL, text("paid"));
        rig.only(tab, "total", EQUAL, Draft::Integer(String::from("10")));
        let this = rig.collection(tab).this().clone();
        let ids: Vec<_> = rig
            .collection(tab)
            .builder
            .form()
            .conditions()
            .iter()
            .map(|it| it.id)
            .collect();
        rig.change(tab, |form| {
            form.ask_for(ids[0]);
            form.ask_for(ids[1]);
            form.set_when_empty("total", WhenEmpty::DropCondition);
            form.name_value(ids[0], "state");
        });
        rig.forget();
        rig.read(Reading::Run(tab));
        let asking = rig.front.firestore.asking.as_mut().unwrap();
        assert_eq!(asking.then, Then::Run(tab));
        let asked: Vec<_> = asking
            .answers()
            .iter()
            .map(|it| (it.name.clone(), it.asks))
            .collect();
        let value = |kind, may_be_empty| Asks::Value { kind, may_be_empty };
        assert_eq!(
            asked,
            [
                (String::from("state"), value(Kind::String, false)),
                (String::from("total"), value(Kind::Integer, true)),
            ]
        );
        asking.set(0, text("open"));
        // An empty answer leaves its condition out.
        rig.read(Reading::Settle(true));
        assert_eq!((rig.ids(tab).len(), rig.sent()), (10, 1));
        let edition = rig.front.firestore.edition_in(tab);
        assert!(!rig.collection(tab).is_changed(edition));
        // A refresh repeats the answers; the next run asks, beginning with them.
        rig.read(Reading::Refresh(tab));
        assert_eq!(rig.ids(tab).len(), 10);
        rig.read(Reading::Run(tab));
        let asking = rig.front.firestore.asking.as_ref().unwrap();
        assert_eq!(asking.answers()[0].draft(), &text("open"));
        rig.read(Reading::Settle(false));
        assert!(rig.front.firestore.asking.is_none());

        // Another operator asks for a list; a value of its own asks for nothing.
        rig.change(tab, |form| form.set_operator(ids[0], IN));
        let declared = |rig: &mut Rig, name: &str| {
            rig.collection(tab)
                .builder
                .form()
                .declared(name)
                .map(|it| it.kind)
        };
        assert_eq!(declared(&mut rig, "state"), Some(Kind::Array));
        rig.change(tab, |form| form.write_value(ids[0], &this));
        assert_eq!(declared(&mut rig, "state"), None);
        rig.change(tab, |form| form.name_value(ids[1], "1"));
        assert!(
            rig.collection(tab)
                .builder
                .checked(edition)
                .runnable()
                .is_none()
        );
        let form = rig.collection(tab).builder.form();
        assert!(matches!(
            form.conditions()[1].compared,
            Compared::Asked { .. }
        ));
    }

    #[test]
    fn a_refusal_names_the_rule_and_never_the_answer() {
        covers!("FS-057", "SEC-091");
        let mut rig = Rig::with_orders();
        let tab = rig.open("orders");
        rig.only(tab, "total", IN, Draft::Array(Vec::new()));
        rig.only(tab, "n", EQUAL, Draft::Integer(String::new()));
        rig.change(tab, |form| {
            let ids: Vec<_> = form.conditions().iter().map(|it| it.id).collect();
            for id in ids {
                form.ask_for(id);
            }
        });
        rig.read(Reading::Run(tab));
        let asking = rig.front.firestore.asking.as_mut().unwrap();
        asking.set(0, Draft::Array((0..31).map(|_| text(SECRET)).collect()));
        asking.set(1, Draft::Integer(SECRET.to_owned()));
        rig.forget();
        rig.read(Reading::Settle(true));
        let asking = rig.front.firestore.asking.as_mut().unwrap();
        let problem = asking.answers()[1].problem.clone().unwrap();
        assert!(asking.answers()[0].problem.is_none());
        asking.set(1, Draft::Integer(String::from("1")));
        rig.read(Reading::Settle(true));
        let asking = rig.front.firestore.asking.as_ref().unwrap();
        let refusal = asking.refusal.clone().unwrap();
        assert!(refusal.contains("31"));
        for said in [problem, refusal, format!("{asking:?}")] {
            assert!(!said.contains(SECRET));
        }
        assert_eq!(rig.sent(), 0);
    }

    /// The query JSON of the first `limit` orders, of the database `named` if any.
    fn orders(limit: u32, named: Option<&str>) -> serde_json::Value {
        let mut query = json!({"firecraft": "query", "formatVersion": 1, "parent": "",
            "structuredQuery": {"from": [{"collectionId": "orders"}], "limit": limit}});
        if let Some(named) = named {
            query["database"] = json!(named);
        }
        query
    }

    impl Rig {
        fn keep(&mut self, name: &str, scope: ScopeParams, limit: u32) -> String {
            let params = saved_queries::SaveParams {
                name: Some(name.to_owned()),
                scope: Some(scope),
                query: Some(orders(limit, None)),
                ..Default::default()
            };
            self.call::<saved_queries::Save>(params).id
        }

        fn databases(&self, databases: &[&str]) -> ScopeParams {
            let all = databases.iter().map(|database| DatabaseParams {
                connection: self.connection.clone(),
                database: (*database).to_owned(),
            });
            ScopeParams::Databases(all.collect())
        }

        fn second(&mut self) -> String {
            let params = AddEmulatorParams {
                project_id: Some(String::from("second-project")),
                name: Some(String::from("Second")),
                firestore: Some(String::from("127.0.0.1:8081")),
                ..Default::default()
            };
            let id = self.call::<AddEmulator>(params).connection.unwrap().id;
            self.settle();
            id
        }

        fn at(&self, connection: &str, database: &str) -> Spot {
            Spot::database(connection, database).at("orders")
        }

        fn front_spot(&self) -> Spot {
            self.front.firestore_tab().unwrap().1
        }

        fn problem(&mut self) -> bool {
            self.front.firestore.library.problem.take().is_some()
        }

        /// Has the status of the one condition of `tab` asked for as `kind`, or left out.
        fn ask_status(&mut self, tab: TabId, kind: Kind) {
            self.only(tab, "status", EQUAL, text(""));
            self.change(tab, |form| {
                let id = form.conditions()[0].id;
                form.ask_for(id);
                form.set_asked_kind("status", kind);
                form.set_when_empty("status", WhenEmpty::DropCondition);
            });
        }
    }

    #[test]
    fn a_query_of_a_database_that_is_gone_runs_nowhere_else() {
        covers!("FS-056");
        let mut rig = Rig::with_orders();
        let tab = rig.open("orders");
        rig.only(tab, "status", EQUAL, text("paid"));
        // The scope that the form begins with.
        rig.save(tab, "Here", "");
        let id = rig.saved()[0].id.clone();
        let other = rig.second();
        rig.read(Reading::Open(rig.at(&other, "(default)")));
        let engine = rig.engine.by(Caller::Interface);
        let params = RemoveParams {
            connection: rig.connection.clone(),
        };
        let name = rig
            .front
            .connections
            .get(&rig.connection)
            .unwrap()
            .name
            .clone();
        let _removing = engine.call_confirming::<Remove>(params, vec![name]);
        rig.settle();
        assert!(!has_place(&rig.saved()[0]));
        rig.forget();
        let before = rig.front_spot();
        for run in [false, true] {
            rig.deed(LibraryDeed::OpenSaved {
                id: id.clone(),
                run,
            });
            assert!(rig.problem());
            assert_eq!((rig.front_spot(), rig.sent()), (before.clone(), 0));
        }
        assert!(rig.fields(rig.front_tab()).is_empty());
    }

    #[test]
    fn a_query_of_several_databases_runs_on_the_one_in_front_or_asks_where() {
        covers!("FS-056");
        let mut rig = Rig::with_orders();
        rig.put_in("other", "orders/one");
        let scope = rig.databases(&["(default)", "other"]);
        let id = rig.keep("Both", scope, 3);
        for database in ["other", "(default)"] {
            let there = rig.at(&rig.connection, database);
            rig.read(Reading::Open(there.clone()));
            rig.deed(LibraryDeed::OpenSaved {
                id: id.clone(),
                run: false,
            });
            assert_eq!(rig.front_spot(), there);
        }
        let third = rig.at(&rig.connection, "third");
        rig.read(Reading::Open(third.clone()));
        rig.forget();
        rig.deed(LibraryDeed::OpenSaved { id, run: true });
        // None of them is in front, so it asks where, and sends nothing yet.
        assert!(!rig.problem());
        assert!(rig.front.firestore.choosing.is_some());
        assert_eq!((rig.front_spot(), rig.sent()), (third, 0));
    }

    #[test]
    fn a_query_that_names_another_database_is_saved_for_that_one() {
        covers!("FS-056", "FS-303");
        let mut rig = Rig::with_orders();
        rig.put_in("other", "users/ada/orders/one");
        let tab = rig.open("users/ada/orders");
        let written = json!({"firecraft": "query", "formatVersion": 1, "parent": "users/{user}",
            "database": "other",
            "structuredQuery": {"from": [{"collectionId": "orders"}], "limit": 1}});
        rig.collection(tab).paste_query(&written.to_string());
        rig.save(tab, "There", "");
        let edition = rig.front.firestore.edition_in(tab);
        assert!(!rig.collection(tab).is_unsaved(edition));
        let saved = rig.saved().remove(0);
        let saved_queries::ScopeView::Databases(on) = &saved.scope else {
            panic!("another scope");
        };
        assert_eq!(on[0].database, "other");
        // What is asked says which database is read.
        rig.read(Reading::Run(tab));
        let asking = rig.front.firestore.asking.as_ref().unwrap();
        assert_eq!(asking.database(), "other");
        rig.read(Reading::Settle(false));

        // Naming a third one is a change, and is not saved over it.
        let third = written.to_string().replace("\"other\"", "\"third\"");
        rig.collection(tab).builder.set_text(&third);
        assert!(rig.collection(tab).is_unsaved(edition));
        rig.deed(LibraryDeed::SaveChanges(tab));
        assert!(rig.problem());
        assert!(rig.collection(tab).is_unsaved(edition));
    }

    #[test]
    fn a_condition_that_was_left_out_begins_left_out() {
        covers!("FS-057", "FS-208");
        let mut rig = Rig::with_orders();
        let tab = rig.open("orders");
        for kind in [Kind::Boolean, Kind::Map, Kind::Bytes, Kind::Integer] {
            rig.collection(tab).clear_query();
            rig.ask_status(tab, kind);
            let empty = kind == Kind::Integer;
            // What cannot look empty is left out until the user chooses.
            for left_out in [!empty, true] {
                rig.read(Reading::Run(tab));
                let asking = rig.front.firestore.asking.as_ref().unwrap();
                assert_eq!(asking.answers()[0].leave_out, left_out, "{kind:?}");
                rig.read(Reading::Settle(true));
                assert_eq!(rig.ids(tab).len(), 20);
            }
        }
        // The same from the history.
        rig.read(Reading::ShowRuns(tab, true));
        let entry = rig.runs().runs[0].entry;
        rig.deed(LibraryDeed::OpenRun { entry, run: true });
        let asking = rig.front.firestore.asking.as_mut().unwrap();
        assert!(asking.answers()[0].leave_out);
        // Once it is chosen it is an answer.
        asking.leave_out(0, false);
        asking.set(0, Draft::Integer(String::from("7")));
        rig.read(Reading::Settle(true));
        assert!(rig.ids(rig.front_tab()).is_empty());
    }

    #[test]
    fn a_late_answer_reaches_only_the_query_that_asked() {
        covers!("ARC-047", "FS-056");
        let mut rig = Rig::with_orders();
        let id = rig.keep("Any", ScopeParams::All, 2);
        let tab = rig.open("orders");
        rig.only(tab, "status", EQUAL, text("paid"));
        rig.save(tab, "Paid", "");
        rig.change(tab, |form| form.limit = String::from("3"));
        // The tab shows another collection before the changes are saved.
        rig.ask(Reading::Library(LibraryDeed::SaveChanges(tab)));
        let users = Spot::database(&rig.connection, "(default)").at("users");
        rig.ask(Reading::Open(users));
        rig.settle();
        let front = rig.front_tab();
        assert!(rig.collection(front).origin().is_none());
        // Back at the query, its changes are saved.
        assert_eq!(front, tab);
        rig.read(Reading::Back(tab));
        rig.read(Reading::Load(tab));
        let edition = rig.front.firestore.edition_in(tab);
        assert!(rig.collection(tab).origin().is_some());
        assert!(!rig.collection(tab).is_unsaved(edition));

        // The user goes on to another connection before the query is there.
        let other = rig.second();
        rig.forget();
        rig.ask(Reading::Library(LibraryDeed::OpenSaved { id, run: false }));
        rig.ask(Reading::Open(rig.at(&other, "(default)")));
        rig.settle();
        assert_eq!(rig.front_spot().connection, rig.connection);
    }

    #[test]
    fn an_answer_is_to_the_query_that_asked_for_it() {
        covers!("ARC-047", "FS-208");
        let mut rig = Rig::with_orders();
        let tab = rig.open("orders");
        rig.ask_status(tab, Kind::String);
        rig.read(Reading::Run(tab));
        rig.change(tab, |form| form.limit = String::from("5"));
        rig.forget();
        rig.read(Reading::Settle(true));
        assert!(rig.problem());
        assert!(rig.front.firestore.asking.is_none());
        assert_eq!(rig.sent(), 0);
    }

    #[test]
    fn a_total_that_was_not_calculated_is_not_lost() {
        covers!("FS-055");
        let mut rig = Rig::with_orders();
        let tab = rig.open("orders");
        rig.run_status(tab, "paid");
        rig.read(Reading::ShowRuns(tab, true));
        let entry = rig.runs().runs[0].entry;
        let _ = rig.change(tab, Form::add_aggregation);
        rig.deed(LibraryDeed::OpenRun { entry, run: false });
        assert_ne!(rig.front_tab(), tab);
        assert_eq!(rig.collection(tab).builder.form().aggregations.len(), 1);
    }

    #[test]
    fn what_is_deleted_is_what_the_question_counted() {
        covers!("FS-055", "FS-056", "SEC-124");
        let mut rig = Rig::with_orders();
        let tab = rig.open("orders");
        rig.run_status(tab, "paid");
        rig.read(Reading::ShowRuns(tab, true));
        rig.deed(LibraryDeed::Delete(Doomed::History(Some(
            rig.connection.clone(),
        ))));
        rig.run_status(tab, "open");
        let counted = |rig: &Rig| {
            let removing = rig.front.firestore.library.removing.as_ref().unwrap();
            let Load::Ready(statement) = &removing.statement else {
                panic!("not answered");
            };
            (removing.count, statement.again_sentence().is_some())
        };
        assert_eq!(counted(&rig), (Some(1), false));
        rig.read(Reading::Delete(true));
        // It is asked again, and says that it is.
        assert_eq!(counted(&rig), (Some(2), true));
        assert_eq!(rig.runs().runs.len(), 2);
        rig.read(Reading::Delete(true));
        assert!(rig.runs().runs.is_empty());

        rig.save(tab, "One", "Shop");
        rig.deed(LibraryDeed::Delete(Doomed::Folder(String::from("Shop"))));
        let params = saved_queries::SaveParams {
            name: Some(String::from("Two")),
            folder: Some(String::from("Shop/Daily")),
            scope: Some(ScopeParams::All),
            query: Some(orders(1, None)),
            ..Default::default()
        };
        let _ = rig.call::<saved_queries::Save>(params);
        rig.read(Reading::Delete(true));
        assert_eq!(counted(&rig), (Some(2), true));
        assert_eq!(rig.saved().len(), 2);
        rig.read(Reading::Delete(true));
        assert!(rig.saved().is_empty());
    }

    #[test]
    fn a_query_that_is_replaced_stays_in_its_folder() {
        covers!("FS-056");
        let mut rig = Rig::with_orders();
        let tab = rig.open("orders");
        rig.save(tab, "Paid", "Shop/Daily");
        for (folder, there) in [("", "Shop/Daily"), ("Old", "Old")] {
            rig.save(tab, "Paid", folder);
            assert!(rig.saving().taken);
            rig.read(Reading::Save { replace: true });
            assert_eq!(rig.saved()[0].folder, there);
        }
    }

    #[test]
    fn what_is_pasted_or_begun_anew_is_no_saved_query() {
        covers!("FS-056", "FS-210");
        let mut rig = Rig::with_orders();
        let tab = rig.open("orders");
        rig.save(tab, "All", "");
        rig.collection(tab).paste_query("no query");
        assert!(rig.collection(tab).origin().is_some(), "it is still there");
        rig.collection(tab)
            .paste_query(&orders(2, None).to_string());
        assert!(rig.collection(tab).origin().is_none());
        rig.save(tab, "Two", "");
        rig.collection(tab).clear_query();
        assert!(rig.collection(tab).origin().is_none());
    }

    #[test]
    fn running_a_saved_query_asks_for_its_document_once() {
        covers!("FS-056", "FS-057");
        let mut rig = Rig::new();
        rig.put("users/bob/orders/one", json!({}));
        let tab = rig.open("users/ada/orders");
        rig.deed(LibraryDeed::Name(Naming::Written(tab)));
        rig.saving().change(|form| {
            form.name = String::from("Orders");
            form.ask_ids = true;
        });
        rig.read(Reading::Save { replace: false });
        let id = rig.saved()[0].id.clone();
        let _ = rig.open("users");
        rig.forget();
        rig.deed(LibraryDeed::OpenSaved { id, run: true });
        let asking = rig.front.firestore.asking.as_mut().unwrap();
        assert_eq!(asking.then, Then::OpenAndRun);
        asking.set(0, text("bob"));
        assert_eq!(rig.sent(), 0);
        rig.read(Reading::Settle(true));
        assert!(rig.front.firestore.asking.is_none());
        assert_eq!(rig.ids(rig.front_tab()), ["one"]);
    }

    #[test]
    fn a_name_typed_past_another_keeps_how_the_value_is_asked_for() {
        covers!("FS-208");
        let mut rig = Rig::with_orders();
        let tab = rig.open("orders");
        rig.ask_status(tab, Kind::String);
        let second = rig.change(tab, |form| {
            let first = form.conditions()[0].id;
            form.name_value(first, "x");
            let root = form.root().id;
            let second = form.add_condition(root).unwrap();
            form.set_field(second, "a");
            form.ask_for(second);
            form.set_asked_kind("a", Kind::Integer);
            for name in ["", "a", "ab"] {
                form.name_value(first, name);
            }
            second
        });
        let form = rig.collection(tab).builder.form();
        let ab = form.declared("ab").unwrap();
        assert_eq!(
            (ab.kind, ab.when_empty),
            (Kind::String, WhenEmpty::DropCondition)
        );
        assert_eq!(form.declared("a").unwrap().kind, Kind::Integer);
        // Written here and asked for anew, it is asked for as it is now.
        let ab = rig.change(tab, |form| {
            let first = form.conditions()[0].id;
            form.name_value(first, "a");
            form.set_draft(first, text("1"));
            first
        });
        let this = rig.collection(tab).this().clone();
        rig.change(tab, |form| {
            form.write_value(ab, &this);
            form.set_draft(ab, Draft::Integer(String::from("1")));
            form.ask_for(ab);
            form.name_value(ab, "abc");
        });
        let form = rig.collection(tab).builder.form();
        assert_eq!(form.declared("abc").unwrap().kind, Kind::Integer);
        // One of two that ask together takes a list: the other goes on as it was.
        rig.change(tab, |form| {
            let first = form.conditions()[0].id;
            form.name_value(first, "a");
            form.set_operator(second, IN);
        });
        let form = rig.collection(tab).builder.form();
        assert_eq!(form.declared("a").unwrap().kind, Kind::Integer);
        assert_eq!(form.declared("a2").unwrap().kind, Kind::Array);
    }

    #[test]
    fn a_document_of_the_path_is_asked_for_and_leads_to_its_collection() {
        covers!("FS-056", "FS-057");
        let mut rig = Rig::new();
        for user in ["ada", "bob"] {
            for order in ["one", "two"] {
                rig.put(&format!("users/{user}/orders/{user}-{order}"), json!({}));
            }
        }
        let tab = rig.open("users/ada/orders");
        rig.change(tab, |form| form.limit = String::from("1"));
        rig.deed(LibraryDeed::Name(Naming::Written(tab)));
        assert_eq!(
            rig.saving().path_with_ids().as_deref(),
            Some("users/ada/orders")
        );
        rig.saving().change(|form| {
            form.name = String::from("One order");
            form.ask_ids = true;
        });
        rig.read(Reading::Save { replace: false });
        let saved = rig.saved().remove(0);
        assert_eq!(saved.query.wildcards, ["user_id"]);
        // The tab reads its own document, which is no change; a change is saved without it.
        let edition = rig.front.firestore.edition_in(tab);
        for limit in ["2", "1"] {
            assert!(!rig.collection(tab).is_unsaved(edition));
            rig.change(tab, |form| form.limit = limit.to_owned());
            assert!(rig.collection(tab).is_unsaved(edition));
            rig.deed(LibraryDeed::SaveChanges(tab));
            assert_eq!(rig.saved()[0].query.wildcards, ["user_id"]);
        }
        assert!(!rig.collection(tab).is_unsaved(edition));

        // Once it is saved for every collection of the name, this one alone is a change.
        for (all_named, target) in [(true, "orders"), (false, "users/ada/orders")] {
            rig.change(tab, |form| form.all_named = all_named);
            assert!(rig.collection(tab).is_unsaved(edition));
            rig.deed(LibraryDeed::SaveChanges(tab));
            assert!(!rig.collection(tab).is_unsaved(edition));
            let saved = rig.saved().remove(0).query.target.unwrap();
            assert_eq!((&*saved.path, saved.collection_group), (target, all_named));
        }
        let pattern = json!({"firecraft": "query", "formatVersion": 1, "parent": "users/{user_id}",
            "structuredQuery": {"from": [{"collectionId": "orders"}], "limit": 1}});
        let _ = rig.call::<saved_queries::Save>(saved_queries::SaveParams {
            id: Some(saved.id.clone()),
            query: Some(pattern),
            ..Default::default()
        });

        // From another place it asks which document, and sends nothing for that.
        let _ = rig.open("users");
        rig.forget();
        let id = saved.id;
        rig.deed(LibraryDeed::OpenSaved {
            id: id.clone(),
            run: false,
        });
        let asking = rig.front.firestore.asking.as_mut().unwrap();
        assert_eq!(
            (asking.then, asking.answers()[0].asks),
            (Then::Open, Asks::Id)
        );
        asking.set(0, text("a/b"));
        rig.read(Reading::Settle(true));
        let asking = rig.front.firestore.asking.as_mut().unwrap();
        assert!(asking.answers()[0].problem.is_some());
        asking.set(0, text("bob"));
        rig.read(Reading::Settle(true));
        let (there, spot) = rig.front.firestore_tab().unwrap();
        assert_eq!((spot.path(), rig.sent()), (Some("users/bob/orders"), 0));
        assert_eq!(rig.collection(there).builder.mode(), Mode::Json);
        assert_eq!(rig.collection(there).origin().unwrap().id, id);

        // Running it asks again, beginning with the document of the tab.
        rig.read(Reading::Run(there));
        let asking = rig.front.firestore.asking.as_mut().unwrap();
        assert_eq!(asking.answers()[0].draft(), &text("bob"));
        rig.read(Reading::Settle(true));
        assert_eq!(rig.ids(there), ["bob-one"]);
        // Another document is another collection: the tab keeps its own.
        rig.read(Reading::Run(there));
        rig.front
            .firestore
            .asking
            .as_mut()
            .unwrap()
            .set(0, text("ada"));
        rig.read(Reading::Settle(true));
        let (third, spot) = rig.front.firestore_tab().unwrap();
        assert_eq!(spot.path(), Some("users/ada/orders"));
        assert_eq!(
            (rig.ids(third), rig.ids(there)),
            (vec!["ada-one".into()], vec!["bob-one".into()])
        );
    }

    #[test]
    fn what_cannot_be_read_or_is_gone_says_so() {
        covers!("FS-055", "FS-056");
        let mut rig = Rig::with_orders();
        let tab = rig.open("orders");
        rig.run_status(tab, "paid");
        rig.read(Reading::ShowRuns(tab, true));
        let entry = rig.runs().runs[0].entry;
        rig.deed(LibraryDeed::OpenRun {
            entry: entry + 9,
            run: true,
        });
        assert!(rig.front.firestore.library.problem.take().is_some());
        rig.deed(LibraryDeed::OpenSaved {
            id: String::from("no"),
            run: false,
        });
        assert!(rig.front.firestore.library.problem.take().is_some());
        rig.deed(LibraryDeed::Delete(Doomed::Saved(String::from("no"))));
        let removing = rig.front.firestore.library.removing.as_ref().unwrap();
        assert!(matches!(removing.statement, Load::Failed(_)));
        assert_eq!(rig.front_tab(), tab);
    }

    #[test]
    fn what_the_saved_data_refuses_keeps_what_was_typed_and_is_tried_again() {
        covers!("FS-055", "FS-056");
        let mut rig = Rig::with_orders();
        let tab = rig.open("orders");
        rig.run_status(tab, "paid");
        rig.kv.cut_after(0);
        rig.save(tab, "Paid", "Shop");
        let form = rig.saving();
        assert_eq!(form.problem.as_ref().unwrap().0, Part::Whole);
        assert!(!form.is_sending() && !form.taken);
        assert_eq!((&*form.name, &*form.folder), ("Paid", "Shop"));
        assert!(rig.collection(tab).origin().is_none());

        // The runs cannot be deleted either, and stay listed.
        rig.read(Reading::StopSaving);
        rig.read(Reading::ShowRuns(tab, true));
        let entry = rig.runs().runs[0].entry;
        rig.deed(LibraryDeed::Delete(Doomed::Run(entry)));
        rig.read(Reading::Delete(true));
        assert!(rig.front.firestore.library.done.is_none());
        assert_eq!(rig.runs().runs.len(), 1);

        rig.kv.restore();
        rig.save(tab, "Paid", "Shop");
        assert!(rig.front.firestore.library.saving.is_none());
        assert_eq!(rig.saved().len(), 1);
    }

    #[test]
    fn a_saved_query_whose_connection_is_gone_stays_listed_and_opens_nowhere() {
        covers!("FS-056");
        let mut rig = Rig::with_orders();
        let tab = rig.open("orders");
        rig.only(tab, "status", EQUAL, text("paid"));
        for (name, reach) in [("Here", Reach::Connection), ("Anywhere", Reach::All)] {
            rig.deed(LibraryDeed::Name(Naming::Written(tab)));
            rig.saving().change(|form| {
                form.name = name.to_owned();
                form.reach = reach;
            });
            rig.read(Reading::Save { replace: false });
        }
        let id = |rig: &Rig, name: &str| {
            let saved = rig.saved();
            saved.iter().find(|it| it.name == name).unwrap().id.clone()
        };
        let other = rig
            .call::<AddEmulator>(AddEmulatorParams {
                project_id: Some(String::from("second-project")),
                name: Some(String::from("Second")),
                firestore: Some(String::from("127.0.0.1:8081")),
                ..Default::default()
            })
            .connection
            .unwrap()
            .id;
        rig.settle();
        let names = |rig: &Rig, connection: &str| -> Vec<String> {
            let library = &rig.front.firestore.library;
            let listed = library.saved_for(connection);
            listed.map(|it| it.name.clone()).collect()
        };
        // The other connection does not list what runs on the first.
        assert_eq!(names(&rig, &other), ["Anywhere"]);
        assert_eq!(names(&rig, &rig.connection).len(), 2);

        let engine = rig.engine.by(Caller::Interface);
        let params = RemoveParams {
            connection: rig.connection.clone(),
        };
        let _removing = engine.call_confirming::<Remove>(params, vec![String::from("Here")]);
        rig.settle();
        assert_eq!(names(&rig, &other).len(), 2);
        let saved = rig.saved();
        let here = saved.iter().find(|it| it.name == "Here").unwrap();
        assert!(!has_place(here));
        rig.forget();
        let here = id(&rig, "Here");
        rig.deed(LibraryDeed::OpenSaved {
            id: here,
            run: true,
        });
        assert!(rig.front.firestore.library.problem.is_some());
        assert!(rig.front.firestore_tab().is_none());
        assert_eq!(rig.sent(), 0);
    }

    #[test]
    fn an_answer_that_comes_after_the_tab_was_closed_changes_nothing() {
        covers!("ARC-047");
        let mut rig = Rig::with_orders();
        let tab = rig.open("orders");
        rig.only(tab, "status", EQUAL, text("paid"));
        rig.change(tab, |form| {
            let id = form.conditions()[0].id;
            form.ask_for(id);
        });
        rig.read(Reading::Run(tab));
        rig.ask(Reading::ShowRuns(tab, true));
        rig.act(super::super::Action::CloseTab(tab));
        assert!(rig.front.firestore.asking.is_none());
        let library = &rig.front.firestore.library;
        assert!(library.runs(&rig.connection, "(default)").is_none());
    }

    #[test]
    fn no_debug_form_of_what_is_kept_shows_a_name_or_a_query() {
        covers!("SEC-091");
        let mut rig = Rig::with_orders();
        let tab = rig.open("orders");
        rig.only(tab, "status", EQUAL, text(SECRET));
        rig.read(Reading::Run(tab));
        rig.save(tab, SECRET, SECRET);
        rig.read(Reading::ShowRuns(tab, true));
        let deed = Reading::Library(LibraryDeed::Fold(SECRET.to_owned()));
        let shown = format!(
            "{deed:?}{:?}{:?}",
            rig.front.firestore.library, rig.front.firestore
        );
        assert!(!shown.contains(SECRET), "{shown}");
        let total = rig.call::<query_history::List>(query_history::ListParams::default());
        assert_eq!(total.total, 1);
    }

    #[test]
    fn are_saved_in_one_step_under_a_name_that_is_free() {
        covers!("FS-056", "SEC-128");
        let mut rig = Rig::new();
        rig.put("orders/one", json!({}));
        let long = "o".repeat(300);
        for path in [String::from("orders"), long, String::from("or\u{202e}ders")] {
            let tab = rig.open(&path);
            for status in ["open", "shut"] {
                rig.run_status(tab, status);
                rig.deed(LibraryDeed::SaveNow(tab));
                rig.settle();
                assert!(rig.front.firestore.library.problem.is_none(), "{path}");
                // It is the one of the tab now, and is offered to be renamed once.
                let (id, name) = rig.front.firestore.library.just_named().unwrap();
                let origin = rig.collection(tab).origin().unwrap();
                assert_eq!((&origin.id, &origin.name), (&id, &name));
                assert!(rig.front.firestore.library.just_named().is_none());
                assert!(name.chars().count() <= saved_queries::MAX_NAME_CHARACTERS);
                assert!(name.contains(" 2025-12-19T00:00:"), "{name}");
            }
        }
        // A name that is taken in the scope gets a number.
        for second in 0..60 {
            let of = DatabaseParams {
                connection: rig.connection.clone(),
                database: String::from("(default)"),
            };
            rig.call::<saved_queries::Save>(saved_queries::SaveParams {
                name: Some(format!("orders 2025-12-19T00:00:{second:02}")),
                scope: Some(ScopeParams::Databases(vec![of])),
                query: Some(
                    json!({"firecraft": "query", "formatVersion": 1, "parent": "",
                    "structuredQuery": {"from": [{"collectionId": "orders"}]}}),
                ),
                replace: true,
                ..Default::default()
            });
        }
        let tab = rig.open("orders");
        rig.run_status(tab, "open");
        rig.deed(LibraryDeed::SaveNow(tab));
        rig.settle();
        let names =
            |rig: &Rig| -> Vec<String> { rig.saved().into_iter().map(|it| it.name).collect() };
        assert!(
            names(&rig).iter().any(|name| name.ends_with(" (2)")),
            "{:?}",
            names(&rig)
        );
    }

    #[test]
    fn fit_a_collection_by_their_scope_and_their_target() {
        covers!("FS-056", "FS-048", "SEC-091");
        let mut rig = Rig::new();
        let connection = rig.connection.clone();
        let another = rig.add_emulator("demo-project", "There");
        rig.settle();
        let on = |database: &str| {
            ScopeParams::Databases(vec![DatabaseParams {
                connection: connection.clone(),
                database: database.to_owned(),
            }])
        };
        let of = |parent: &str, id: &str, group: bool| {
            json!({"firecraft": "query", "formatVersion": 1, "parent": parent,
                "structuredQuery": {"from": [{"collectionId": id, "allDescendants": group}]}})
        };
        for (name, scope, query) in [
            ("here", on("(default)"), of("", "orders", false)),
            ("elsewhere", on("other"), of("", "orders", false)),
            (
                "connection",
                ScopeParams::Connection(connection.clone()),
                of("", "orders", false),
            ),
            (
                "another connection",
                ScopeParams::Connection(another),
                of("", "orders", false),
            ),
            ("all", ScopeParams::All, of("", "orders", false)),
            ("group", ScopeParams::All, of("", "orders", true)),
            (
                "below",
                ScopeParams::All,
                of("users/{uid}", "orders", false),
            ),
            (
                "below ada",
                ScopeParams::All,
                of("users/ada", "orders", false),
            ),
            (
                "twice",
                ScopeParams::All,
                of("users/{uid}/orders/{uid}", "lines", false),
            ),
        ] {
            rig.call::<saved_queries::Save>(saved_queries::SaveParams {
                name: Some(name.to_owned()),
                scope: Some(scope),
                query: Some(query),
                ..Default::default()
            });
        }
        rig.deed(LibraryDeed::ReadAgain);
        rig.settle();
        let fits = |rig: &Rig, path: &str, group: bool| -> Vec<String> {
            let spot = Spot::database(&rig.connection, "(default)").at(path);
            let view = rig.front.connections.get(&rig.connection).unwrap();
            let library = &rig.front.firestore.library;
            let chips = library.chips(&spot, group, view, Edition::Standard);
            chips.into_iter().map(|chip| chip.name).collect()
        };
        assert_eq!(fits(&rig, "orders", false), ["all", "connection", "here"]);
        assert_eq!(fits(&rig, "orders", true), ["group"]);
        assert_eq!(
            fits(&rig, "users/ada/orders", false),
            ["below", "below ada"]
        );
        assert_eq!(fits(&rig, "users/bob/orders", false), ["below"]);
        // One name stands for one ID.
        assert_eq!(fits(&rig, "users/a/orders/a/lines", false), ["twice"]);
        assert!(fits(&rig, "users/a/orders/b/lines", false).is_empty());
        let view = rig.front.connections.get(&rig.connection).unwrap();
        let spot = rig.root().at("orders");
        let chips = rig
            .front
            .firestore
            .library
            .chips(&spot, false, view, Edition::Standard);
        assert!(!format!("{chips:?}").contains("here"));
    }
}
