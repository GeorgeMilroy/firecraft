//! The runs that are kept, the saved queries, and what a query asks for before it runs.

#[cfg(test)]
mod kept_queries {
    use firecraft_engine::Caller;
    use firecraft_engine::commands::connections::{
        AddEmulator, AddEmulatorParams, Remove, RemoveParams,
    };
    use firecraft_engine::commands::query_history;
    use firecraft_engine::commands::saved_queries::{self, SavedQueryView, ScopeParams};
    use firecraft_model::firestore::Kind;
    use firecraft_model::firestore::query::{FieldOperator, WhenEmpty};
    use firecraft_testkit::covers;
    use serde_json::json;

    use super::super::{Reading, Rig, SECRET};
    use crate::app::front::firestore::asking::{Asks, Then};
    use crate::app::front::firestore::library::{
        Doomed, LibraryDeed, Naming, Part, Reach, Runs, Saving, has_place,
    };
    use crate::app::front::firestore::query::Mode;
    use crate::app::front::firestore::query::form::{Compared, Operator};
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
        let there = crate::app::front::firestore::spot::Spot::database(&rig.connection, "other");
        rig.read(Reading::Open(there.at("orders")));
        let tab = rig.front_tab();
        rig.change(tab, |form| form.limit = String::from("5"));
        for reach in Reach::ALL {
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
            let of_all = matches!(saved.scope, saved_queries::ScopeView::All);
            rig.forget();
            rig.deed(LibraryDeed::OpenSaved {
                id: saved.id,
                run: false,
            });
            let (_, spot) = rig.front.firestore_tab().unwrap();
            // One of every connection runs on the database that is shown.
            assert_eq!(spot.path(), Some("orders"));
            assert!(of_all || spot.database == "other");
            assert_eq!(rig.sent(), 0);
        }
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
        let there = crate::app::front::firestore::spot::Spot::database(&rig.connection, "other");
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
}
