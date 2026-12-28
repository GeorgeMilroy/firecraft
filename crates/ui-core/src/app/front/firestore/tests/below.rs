//! What the tree of a collection loads below its documents, and **Expand all**.

#[cfg(test)]
mod what_is_below_a_document {
    use firecraft_model::firestore::{DatabaseName, DocumentPath, Timestamp, Value};
    use firecraft_testkit::covers;
    use serde_json::json;

    use super::super::super::collection::{Collection, DataView, Expansion, TreeDeed};
    use super::super::super::many::Among;
    use super::super::super::spot::Spot;
    use super::super::super::versions::Version;
    use super::super::super::writing::{Answer, Landed, New, Now, WriteDeed};
    use super::super::super::{Asker, Reading};
    use super::super::{Mood, Rig, SECRET};
    use crate::app::front::firestore::columns::Arrange;
    use crate::app::workspace::model::TabId;
    use crate::data_views::editors::Draft;
    use crate::data_views::rows::{DataRow, Mark, MetaValue};
    use crate::data_views::tree_nodes::{Lazy, NodePath, Step, Tail};
    use crate::tokens::data::REMEMBERED_CHANGES;

    /// The node at `steps`: a number is a document, and a name a collection.
    fn node(steps: &str) -> NodePath {
        let step = |step: &str| match step.parse() {
            Ok(at) => Step::Row(at),
            Err(_) => Step::Group(step.to_owned()),
        };
        NodePath(steps.split('/').map(step).collect())
    }

    impl Rig {
        fn load(&mut self, tab: TabId, steps: &str) {
            self.read(Reading::Tree(tab, TreeDeed::Load(None, node(steps))));
        }

        fn expand(&mut self, tab: TabId, steps: &str, limit: u32) {
            self.read(Reading::Tree(
                tab,
                TreeDeed::ExpandAll(None, node(steps), limit),
            ));
        }

        fn shows(&self, tab: TabId) -> &Collection {
            self.front.firestore.collection(tab).unwrap()
        }

        /// The collections below a document, or the IDs of the documents of a collection, those
        /// that were deleted in brackets, and what ends them.
        fn listed_at(&self, tab: TabId, steps: &str) -> String {
            let children = self.shows(tab).children();
            let node = node(steps);
            let id = |row: &std::sync::Arc<DataRow>| {
                if row.is_deleted() {
                    format!("({})", row.id)
                } else {
                    row.id.clone()
                }
            };
            let mut said = match children.get(node.steps()) {
                None => return String::from("not loaded"),
                Some(Lazy::Loading) => return String::from("loading"),
                Some(Lazy::Failed(why)) => return format!("failed: {why}"),
                Some(Lazy::Groups(names)) => names.join(" "),
                Some(Lazy::Rows { rows, .. }) => rows.iter().map(id).collect::<Vec<_>>().join(" "),
            };
            match children.tail(node.steps()) {
                None => {}
                Some(Tail::More) => said.push_str(" more"),
                Some(Tail::Loading) => said.push_str(" loading"),
                Some(Tail::Failed(_)) => said.push_str(" failed"),
            }
            said
        }

        fn is_open(&self, tab: TabId, steps: &str) -> bool {
            self.shows(tab).looks.open.contains(&node(steps))
        }

        /// What was said since the last time.
        fn told(&mut self) -> String {
            let news = self.news().into_iter().map(|it| it.text);
            news.collect::<Vec<_>>().join("\n")
        }

        fn wants(&mut self, tab: TabId, edit: &str, n: &str) {
            let spot = self.root().at(edit);
            let edit = self.edit(tab, &spot);
            self.types(edit, "n", Draft::Integer(n.to_owned()));
            self.send(edit);
        }

        fn deletes_at(&mut self, tab: TabId, path: &str) {
            let spot = self.root().at(path);
            self.write(WriteDeed::Delete(tab, vec![spot], Among::Picked, 0, None));
            self.answer_sheet(Answer::Yes);
        }

        fn makes(&mut self, tab: TabId, collection: &str, id: &str) {
            let spot = self.root().at(collection);
            self.write(WriteDeed::CreateNew(tab, New::Document(spot)));
            let number = self.sheet().unwrap().number();
            let making = self.front.firestore.writing.making_mut(number).unwrap();
            making.set_id(id.to_owned());
            self.answer_sheet(Answer::Yes);
            self.agree();
        }

        /// The document at `path` of `database` turns out to be `now`.
        fn lands(&mut self, database: &str, path: &str, now: Now) {
            let mut spot = self.root().at(path);
            spot.database = database.to_owned();
            let landed = Landed {
                to: self.front.firestore.leads[&spot.connection].clone(),
                this: DatabaseName::new("demo-project", database).unwrap(),
                path: DocumentPath::from_text(path).unwrap(),
                spot,
                now,
            };
            self.front.firestore.land(landed);
        }

        /// The value `n` of the document at `steps`.
        fn n_at(&self, tab: TabId, steps: &str, at: usize) -> i64 {
            let children = self.shows(tab).children();
            let Some(Lazy::Rows { rows, .. }) = children.get(node(steps).steps()) else {
                panic!("nothing is loaded there");
            };
            match rows.get(at).unwrap().fields.get("n") {
                Some(Value::Integer(n)) => *n,
                _ => panic!("no number"),
            }
        }
    }

    /// `users/ada` with the collections `notes` of one document and `orders` of `count`, and
    /// `users/bo` with none. A page is ten documents.
    fn ada(count: usize) -> (Rig, TabId) {
        let mut rig = Rig::new();
        let one = || json!({"n": {"integerValue": "1"}});
        rig.put(
            "users/ada",
            json!({"n": {"integerValue": "1"},
                "m": {"mapValue": {"fields": {"in": {"arrayValue": {"values":
                    [{"nullValue": null}]}}}}}}),
        );
        rig.put("users/bo", one());
        rig.put("users/ada/notes/first", one());
        for at in 0..count {
            rig.put(&format!("users/ada/orders/o{at:02}"), one());
        }
        rig.set("behavior.firestore_page_size", 10);
        let tab = rig.open("users");
        rig.front.firestore.collection_mut(tab).unwrap().looks.view = DataView::Tree;
        rig.forget();
        (rig, tab)
    }

    #[test]
    fn is_loaded_a_page_at_a_time_and_only_when_it_is_asked_for() {
        covers!("FS-005", "FS-140");
        let (mut rig, tab) = ada(12);
        assert_eq!(rig.listed_at(tab, "0"), "not loaded");
        rig.load(tab, "0");
        assert_eq!(
            (rig.sent(), rig.listed_at(tab, "0")),
            (1, "notes orders".into())
        );
        assert_eq!(rig.listed_at(tab, "0/orders"), "not loaded");
        rig.load(tab, "0/orders");
        assert_eq!(rig.sent(), 2);
        assert!(rig.listed_at(tab, "0/orders").ends_with("o09 more"));
        let reads = |rig: &Rig| {
            let meter = &rig.front.firestore.meter;
            let figures = meter.of_tab(&super::super::tab_name(tab), &rig.root(), true);
            figures.exact.reads
        };
        let before = reads(&rig);
        rig.load(tab, "0/orders");
        assert_eq!(reads(&rig), before + 2, "the tab counts what came");
        assert!(rig.listed_at(tab, "0/orders").ends_with("o10 o11"));
        // What is whole is not asked for once more, nor one that is on its way.
        rig.load(tab, "0/orders");
        rig.load(tab, "0");
        assert_eq!(rig.sent(), 3);
        rig.ask(Reading::Tree(tab, TreeDeed::Load(None, node("1"))));
        rig.load(tab, "1");
        assert_eq!((rig.sent(), rig.listed_at(tab, "1")), (4, String::new()));
        // A document knows its own place, however deep it is, and a node that is not there none.
        let of = |steps: &str| {
            let spot = rig.shows(tab).spot_of_node(None, &node(steps));
            spot.map(|spot| spot.path().unwrap().to_owned())
        };
        assert_eq!(of("0/orders/11").unwrap(), "users/ada/orders/o11");
        assert_eq!(of("0/notes").unwrap(), "users/ada/notes");
        assert!(of("0/orders/12").is_none() && of("7").is_none());
        assert!(
            rig.shows(tab)
                .spot_of_node(None, &node("0").with(Step::Field("m".into())))
                .is_none()
        );
    }

    #[test]
    fn that_is_refused_says_why_and_can_be_asked_for_again() {
        covers!("FS-005");
        let (mut rig, tab) = ada(12);
        rig.mood(Mood::Refuses);
        rig.load(tab, "0");
        assert!(rig.listed_at(tab, "0").starts_with("failed: "));
        rig.answer_all();
        rig.load(tab, "0");
        rig.load(tab, "0/orders");
        rig.mood(Mood::Refuses);
        rig.load(tab, "0/orders");
        assert!(
            rig.listed_at(tab, "0/orders").ends_with("o09 failed"),
            "its rows stay"
        );
        rig.answer_all();
        rig.load(tab, "0/orders");
        assert!(rig.listed_at(tab, "0/orders").ends_with("o11"));
    }

    #[test]
    fn is_expanded_whole_within_the_limit_without_a_question() {
        covers!("FS-005", "FS-140");
        let (mut rig, tab) = ada(12);
        rig.put(
            "users/ada/orders/o11/lines/one",
            json!({"m": {"mapValue": {}}}),
        );
        assert_eq!(rig.shows(tab).expanding_needs(None, &node("0")), Some(1));
        rig.expand(tab, "0", 100);
        assert!(rig.shows(tab).expansion().is_none());
        assert_eq!(rig.listed_at(tab, "0/orders/11/lines"), "one");
        // The collections of 15 documents, and the pages of 3 collections.
        assert_eq!(rig.sent(), 1 + 1 + 12 + 1 + 2 + 1 + 1);
        for steps in [
            "0",
            "0/orders",
            "0/orders/11",
            "0/orders/11/lines",
            "0/notes/0",
        ] {
            assert!(rig.is_open(tab, steps), "{steps}");
        }
        assert!(!rig.is_open(tab, "1"));
        let map = node("0").with(Step::Field("m".into()));
        let list = map.with(Step::Field("in".into()));
        let open = &rig.shows(tab).looks.open;
        assert!(open.contains(&map) && open.contains(&list));
        assert!(rig.told().contains("is loaded and expanded"));
        // All of it is there: once more asks for nothing.
        rig.forget();
        assert_eq!(rig.shows(tab).expanding_needs(None, &node("0")), Some(0));
        let collection = rig.front.firestore.collection_mut(tab).unwrap();
        collection.collapse_all(None, &node("0/orders"));
        assert!(rig.is_open(tab, "0") && rig.is_open(tab, "0/notes"));
        assert!(!rig.is_open(tab, "0/orders") && !rig.is_open(tab, "0/orders/11/lines"));
        rig.expand(tab, "0", 1);
        assert_eq!(rig.sent(), 0);
        assert!(rig.is_open(tab, "0/orders/11/lines"));
    }

    #[test]
    fn is_asked_about_above_the_limit_and_again_when_more_turns_out_to_be_needed() {
        covers!("FS-005", "FS-140");
        let (mut rig, tab) = ada(8);
        rig.expand(tab, "0", 3);
        // The collections of the document, then the documents of both, then eight and one more.
        let asks = rig.shows(tab).expansion().unwrap();
        assert_eq!((rig.sent(), rig.told()), (2, String::new()));
        assert_eq!(
            asks,
            Expansion::Asks {
                sent: 2,
                due: 2,
                up_to: 7
            }
        );
        rig.read(Reading::Tree(tab, TreeDeed::GoOn(true)));
        let Some(Expansion::Asks { sent, due, .. }) = rig.shows(tab).expansion() else {
            panic!("it went on without asking");
        };
        assert!(sent <= 7 && sent + due > 7);
        assert_eq!(rig.sent(), sent);
        // What came is there when the user wants no more.
        rig.read(Reading::Tree(tab, TreeDeed::GoOn(false)));
        assert_eq!(rig.sent(), sent);
        assert!(rig.shows(tab).expansion().is_none());
        assert!(rig.told().contains("What was loaded stays"));
        assert_eq!(rig.listed_at(tab, "0"), "notes orders");
        // An answer to no question does nothing.
        rig.read(Reading::Tree(tab, TreeDeed::GoOn(true)));
        assert_eq!(rig.sent(), sent);
    }

    #[test]
    fn that_begins_to_ask_shows_what_has_come() {
        covers!("FS-005");
        for limit in 1..=6 {
            let (mut rig, tab) = ada(8);
            rig.ask(Reading::Tree(
                tab,
                TreeDeed::ExpandAll(None, node("0"), limit),
            ));
            let mut before = rig.shows(tab).tree_revision();
            for _ in 0..40 {
                rig.spawner.run_until_stalled();
                rig.front.follow();
                let shows = rig.shows(tab);
                let drawn = std::mem::replace(&mut before, shows.tree_revision());
                if matches!(shows.expansion(), Some(Expansion::Asks { .. })) {
                    assert_ne!(drawn, before, "with a limit of {limit}");
                    break;
                }
            }
            let asks = rig.shows(tab).expansion();
            assert!(matches!(asks, Some(Expansion::Asks { .. })), "{limit}");
        }
    }

    #[test]
    fn is_stopped_at_any_request_and_keeps_what_came() {
        covers!("FS-005", "FS-140");
        let (mut rig, tab) = ada(12);
        rig.load(tab, "0");
        rig.forget();
        rig.ask(Reading::Tree(
            tab,
            TreeDeed::ExpandAll(None, node("0"), 100),
        ));
        for _ in 0..3 {
            rig.spawner.run_until_stalled();
            rig.front.follow();
        }
        assert!(matches!(
            rig.shows(tab).expansion(),
            Some(Expansion::Runs { sent: 4, .. })
        ));
        assert!(rig.shows(tab).is_loading_below());
        rig.read(Reading::Tree(tab, TreeDeed::Stop));
        assert_eq!(rig.sent(), 3, "the one that was on its way was never begun");
        assert!(!rig.shows(tab).is_loading_below());
        assert!(rig.told().contains("was stopped"));
        assert_eq!(rig.listed_at(tab, "0/notes"), "first");
        // It goes on from there, and closing the node ends it too.
        rig.ask(Reading::Tree(
            tab,
            TreeDeed::ExpandAll(None, node("0"), 100),
        ));
        let collection = rig.front.firestore.collection_mut(tab).unwrap();
        collection.collapse_all(None, &node("0"));
        assert!(!rig.shows(tab).is_loading_below());
        rig.settle();
        assert_eq!(rig.sent(), 3);
    }

    #[test]
    fn that_fails_ends_the_expansion_and_says_so() {
        covers!("FS-005");
        let (mut rig, tab) = ada(3);
        rig.refuse_after(2);
        rig.expand(tab, "0", 100);
        assert_eq!(rig.sent(), 3, "none is sent after the one that failed");
        assert!(rig.shows(tab).expansion().is_none());
        assert!(rig.told().contains("a request failed"));
        assert_eq!(rig.listed_at(tab, "0/notes"), "first");
    }

    #[test]
    fn asks_before_it_is_a_large_read() {
        covers!("PRD-015");
        let (mut rig, tab) = ada(40);
        rig.set("safety.large_read_items", 15);
        rig.load(tab, "0");
        rig.load(tab, "0/orders");
        rig.load(tab, "0/orders");
        let question = rig.front.firestore.question(Some(tab)).unwrap();
        assert_eq!(question.spot.path(), Some("users/ada/orders"));
        let Asker::Tab(of) = question.asker else {
            panic!("the tab asks");
        };
        assert_eq!(of, tab);
        rig.forget();
        rig.no(tab);
        assert_eq!(rig.sent(), 0);
        assert!(rig.listed_at(tab, "0/orders").ends_with("o09 failed"));
        // In an expansion the answer lets it go on, and a refusal ends it.
        rig.expand(tab, "0/orders", 100);
        assert_eq!(rig.sent(), 10, "what is below the documents that are there");
        let asker = rig.front.firestore.question(Some(tab)).unwrap().asker;
        rig.read(Reading::Answer(asker, true));
        assert!(rig.sent() > 10);
        assert!(!rig.listed_at(tab, "0/orders").ends_with("o09 failed"));
        while rig.front.firestore.question(Some(tab)).is_some() {
            rig.no(tab);
        }
        assert!(rig.shows(tab).expansion().is_none());
    }

    #[test]
    fn takes_the_question_of_the_tab_back_when_it_is_stopped() {
        covers!("PRD-015");
        let mut rig = Rig::with_users(60);
        rig.set("safety.large_read_items", 55);
        let tab = rig.open("users");
        rig.read(Reading::MoreInTab(tab));
        assert!(rig.front.firestore.question(Some(tab)).is_some());
        rig.forget();
        rig.read(Reading::Stop(tab));
        assert!(rig.front.firestore.question(Some(tab)).is_none());
        assert_eq!((rig.sent(), rig.ids(tab).len()), (0, 50));
        // It can be asked for again.
        rig.read(Reading::MoreInTab(tab));
        let asker = rig.front.firestore.question(Some(tab)).unwrap().asker;
        rig.read(Reading::Answer(asker, true));
        assert_eq!((rig.sent(), rig.ids(tab).len()), (1, 60));
    }

    #[test]
    fn shows_the_users_own_changes_after_every_later_page() {
        covers!("FS-205", "FS-012");
        let (mut rig, tab) = ada(12);
        rig.load(tab, "0");
        rig.load(tab, "0/orders");
        rig.wants(tab, "users/ada/orders/o03", "7");
        assert_eq!(rig.n_at(tab, "0/orders", 3), 7);
        rig.deletes_at(tab, "users/ada/orders/o04");
        assert!(rig.listed_at(tab, "0/orders").contains(" (o04) "));
        // It is not there any more to what acts.
        let gone = rig.root().at("users/ada/orders/o04");
        let known = rig.front.firestore.known_in(tab, None, &gone);
        assert!(matches!(known, Some(super::super::Found::Missing { .. })));
        rig.makes(tab, "users/ada/orders", "o03b");
        rig.makes(tab, "users/ada/orders", "zz");
        assert!(
            rig.listed_at(tab, "0/orders").ends_with("o09 o03b more"),
            "one comes later"
        );
        rig.load(tab, "0/orders");
        let all = "o00 o01 o02 o03 (o04) o05 o06 o07 o08 o09 o03b o10 o11 zz";
        assert_eq!(
            rig.listed_at(tab, "0/orders"),
            all,
            "each once, and each at its place"
        );
        assert_eq!(rig.n_at(tab, "0/orders", 3), 7);
        // A new collection is listed with its first document.
        rig.makes(tab, "users/ada/paid", "one");
        assert_eq!(rig.listed_at(tab, "0"), "notes orders paid");
    }

    #[test]
    fn stays_below_its_document_when_another_comes_before_it() {
        covers!("FS-205", "FS-005");
        let (mut rig, tab) = ada(2);
        rig.put("users/bo/bills/b0", json!({}));
        rig.expand(tab, "1", 100);
        assert_eq!(rig.listed_at(tab, "1/bills"), "b0");
        rig.ask(Reading::Tree(
            tab,
            TreeDeed::ExpandAll(None, node("0"), 100),
        ));
        rig.makes(tab, "users", "aa");
        assert_eq!(rig.ids(tab), ["aa", "ada", "bo"]);
        assert_eq!(rig.listed_at(tab, "2/bills"), "b0");
        assert_eq!(rig.listed_at(tab, "0"), "not loaded");
        assert_eq!(
            rig.listed_at(tab, "1/orders"),
            "o00 o01",
            "it went on below its document"
        );
        let spot = rig
            .shows(tab)
            .spot_of_node(None, &node("2/bills/0"))
            .unwrap();
        assert_eq!(spot.path(), Some("users/bo/bills/b0"));
    }

    #[test]
    fn shows_a_change_that_a_page_on_its_way_does_not_know() {
        covers!("FS-205");
        let (mut rig, tab) = ada(5);
        rig.load(tab, "0");
        let spot = rig.root().at("users/ada/orders/o01");
        rig.read(Reading::OpenInNewTab(spot.clone()));
        let edit = rig.front.workspace.focused_tab().unwrap().id();
        // The page is answered as the documents were, and taken in after the changes.
        rig.ask(Reading::Tree(tab, TreeDeed::Load(None, node("0/orders"))));
        rig.spawner.run_until_stalled();
        let gone = rig.root().at("users/ada/orders/o02");
        let path = DocumentPath::from_text(gone.path().unwrap());
        let path = path.unwrap();
        let number = rig.front.firestore.known_in(edit, None, &spot);
        let Some(super::super::Found::Document(mut row)) = number else {
            panic!("the document is open");
        };
        let nine = Value::Integer(9);
        let _ = row.fields.insert(String::from("n"), nine);
        let mut now = Version::of_row(&row).unwrap();
        now.updated = Timestamp::parse_rfc3339("2026-12-22T00:00:00Z").unwrap();
        let of = DocumentPath::from_text(spot.path().unwrap()).unwrap();
        let collection = rig.front.firestore.collection_mut(tab).unwrap();
        collection.landed(&spot, &of, Some(&std::sync::Arc::new(now)), None);
        collection.landed(&gone, &path, None, Some(time(LATER)));
        rig.settle();
        assert_eq!(rig.listed_at(tab, "0/orders"), "o00 o01 (o02) o03 o04");
        assert_eq!(rig.n_at(tab, "0/orders", 1), 9);
    }

    /// The collection group `c` with `c/a` and `c/a/c/b`, which are both among its rows, `b` below
    /// `a` too. Below `b` are `lines` of twelve.
    fn nested() -> (Rig, TabId) {
        let mut rig = Rig::new();
        let one = || json!({"n": {"integerValue": "1"}});
        rig.put("c/a", one());
        rig.put("c/a/c/b", one());
        for at in 0..12 {
            rig.put(&format!("c/a/c/b/lines/l{at:02}"), one());
        }
        rig.set("behavior.firestore_page_size", 10);
        rig.read(Reading::OpenGroup(rig.root().at("c")));
        let tab = rig.front.firestore_tab().unwrap().0;
        rig.front.firestore.collection_mut(tab).unwrap().looks.view = DataView::Tree;
        assert_eq!(rig.ids(tab), ["c/a", "c/a/c/b"]);
        rig.forget();
        (rig, tab)
    }

    #[test]
    fn that_stands_twice_in_a_group_is_loaded_at_both_of_its_nodes() {
        covers!("FS-005", "FS-140");
        for (loads, other) in [("1", "0/c/0"), ("0/c/0", "1")] {
            let (mut rig, tab) = nested();
            rig.load(tab, "0");
            rig.load(tab, "0/c");
            let lines = |steps: &str| format!("{steps}/lines");
            rig.load(tab, loads);
            rig.load(tab, &lines(loads));
            for steps in [loads, other] {
                assert_eq!(rig.listed_at(tab, steps), "lines", "{steps}");
                let listed = rig.listed_at(tab, &lines(steps));
                assert!(listed.starts_with("l00") && listed.ends_with("l09 more"));
            }
            // It goes on at the other, and is asked for once.
            rig.load(tab, &lines(other));
            assert_eq!(rig.sent(), 5);
            for steps in [loads, other] {
                assert!(rig.listed_at(tab, &lines(steps)).ends_with("l10 l11"));
            }
            // All of it is there: expanding either opens it and sends nothing for it.
            rig.forget();
            for steps in [loads, other] {
                assert_eq!(rig.shows(tab).expanding_needs(None, &node(steps)), Some(12));
                assert!(!rig.is_open(tab, &lines(steps)));
            }
            rig.expand(tab, loads, 100);
            assert_eq!(rig.sent(), 12);
            assert!(rig.is_open(tab, &lines(loads)) && !rig.is_open(tab, &lines(other)));
            rig.expand(tab, other, 100);
            assert_eq!(rig.sent(), 12);
            assert!(rig.is_open(tab, &lines(other)));
        }
    }

    #[test]
    fn of_a_group_is_found_wherever_its_documents_stand() {
        covers!("FS-005", "FS-044", "FS-205");
        let (mut rig, tab) = nested();
        for steps in ["1", "1/lines"] {
            rig.load(tab, steps);
        }
        let nodes = |rig: &Rig, path: &str| {
            let spot = rig.root().at(path);
            rig.shows(tab).nodes_of(&spot, &mut Default::default())
        };
        assert_eq!(nodes(&rig, "c/a/c/b"), [node("1")]);
        assert_eq!(nodes(&rig, "c/a/c/b/lines/l03"), [node("1/lines/3")]);
        // The other place comes later, and shows what was loaded before.
        assert_eq!(rig.listed_at(tab, "0/c/0"), "not loaded");
        rig.load(tab, "0");
        rig.load(tab, "0/c");
        assert_eq!(rig.listed_at(tab, "0/c/0"), "lines");
        assert_eq!(nodes(&rig, "c/a/c/b"), [node("1"), node("0/c/0")]);
        let both = ["1/lines/3", "0/c/0/lines/3"].map(node);
        assert_eq!(nodes(&rig, "c/a/c/b/lines/l03"), both);
        assert!(nodes(&rig, "c/a/c/z").is_empty() && nodes(&rig, "x/a").is_empty());
        // A change shows at both.
        rig.deletes_at(tab, "c/a/c/b/lines/l00");
        for steps in ["1/lines", "0/c/0/lines"] {
            assert!(rig.listed_at(tab, steps).starts_with("(l00) l01"));
        }
    }

    /// The collection group `c`, whose document `c/a/c/x` is the first of the second page and stands
    /// below `c/a` too, with the collections of `c/a`. The second page is read as it was with the
    /// first, or `as_now`, as it is after a change that could not be read.
    fn apart(as_now: bool) -> (Rig, TabId) {
        let mut rig = Rig::new();
        let one = || json!({"n": {"integerValue": "1"}});
        for at in 0..9 {
            rig.put(&format!("c/{at}"), one());
        }
        rig.put("c/a", one());
        rig.put("c/a/c/x", one());
        rig.set("behavior.firestore_page_size", 10);
        rig.read(Reading::OpenGroup(rig.root().at("c")));
        let tab = rig.front.firestore_tab().unwrap().0;
        rig.front.firestore.collection_mut(tab).unwrap().looks.view = DataView::Tree;
        rig.load(tab, "9");
        assert_eq!(rig.ids(tab).last().unwrap(), "c/a");
        if as_now {
            let spot = rig.root().at("c/a/c/x");
            let path = DocumentPath::from_text("c/a/c/x").unwrap();
            let collection = rig.front.firestore.collection_mut(tab).unwrap();
            collection.lost(&spot, &path);
        }
        (rig, tab)
    }

    /// Asks for the second page of the rows, or else for what is in the collection below `c/a`.
    fn loads(rig: &mut Rig, tab: TabId, rows: bool) {
        rig.ask(if rows {
            Reading::MoreInTab(tab)
        } else {
            Reading::Tree(tab, TreeDeed::Load(None, node("9/c")))
        });
    }

    /// Another client writes `n` in `c/a/c/x`.
    fn writes(rig: &Rig, n: &str) {
        let fields = json!({"n": {"integerValue": n}});
        let mut documents = rig.network.documents.lock().unwrap();
        documents.change("(default)", "c/a/c/x", fields);
    }

    /// What the two nodes of `c/a/c/x` show, and what an edit of it begins with; none where it is
    /// deleted.
    fn at_both(rig: &Rig, tab: TabId) -> [Option<i64>; 4] {
        let spot = rig.root().at("c/a/c/x");
        let n = |fields: &firecraft_model::firestore::Map| match fields.get("n") {
            Some(Value::Integer(n)) => *n,
            _ => panic!("no number"),
        };
        let there = |row: &DataRow| (!row.is_deleted()).then(|| n(&row.fields));
        let shows = rig.shows(tab);
        let children = shows.children();
        let Some(Lazy::Rows { rows, .. }) = children.get(node("9/c").steps()) else {
            panic!("nothing is loaded there");
        };
        let held = rig
            .front
            .firestore
            .held(tab, &spot)
            .unwrap()
            .version
            .unwrap();
        let known = match rig.front.firestore.known_in(tab, None, &spot).unwrap() {
            super::super::Found::Document(row) => Some(n(&row.fields)),
            super::super::Found::Missing { .. } => None,
        };
        let top = there(shows.rows().get(10).unwrap());
        [
            top,
            there(rows.get(0).unwrap()),
            known,
            known.and(Some(n(&held.fields))),
        ]
    }

    #[test]
    fn is_the_later_version_at_both_nodes_whichever_was_read_first() {
        covers!("FS-205", "FS-140");
        for rows_first in [true, false] {
            // One after the other: the second answer is the later one.
            let (mut rig, tab) = apart(!rows_first);
            loads(&mut rig, tab, rows_first);
            rig.settle();
            writes(&rig, "2");
            rig.forget();
            loads(&mut rig, tab, !rows_first);
            rig.settle();
            assert_eq!(at_both(&rig, tab), [Some(2); 4], "{rows_first}");
            assert_eq!(rig.sent(), 1, "nothing is read for it");

            // An older answer that comes late does not take the place of the later one.
            let (mut rig, tab) = apart(!rows_first);
            loads(&mut rig, tab, rows_first);
            rig.spawner.run_until_stalled();
            writes(&rig, "2");
            loads(&mut rig, tab, !rows_first);
            rig.settle();
            assert_eq!(at_both(&rig, tab), [Some(2); 4], "{rows_first}");
        }
    }

    fn time(at: &str) -> Timestamp {
        Timestamp::parse_rfc3339(at).unwrap()
    }

    /// The document with `n`, as it was written `at`.
    fn version(n: i64, at: &str) -> Version {
        Version {
            fields: [("n".into(), Value::Integer(n))].into_iter().collect(),
            created: None,
            updated: time(at),
        }
    }

    const THEN: &str = "2026-12-22T00:00:00Z";
    const LATER: &str = "2026-12-23T00:00:00Z";

    #[test]
    fn that_was_written_anew_stays_when_an_older_deletion_is_told_late() {
        covers!("FS-205");
        let (mut rig, tab) = ada(12);
        rig.load(tab, "0");
        rig.load(tab, "0/orders");
        let (row, deep) = ("users/bo", "users/ada/orders/o01");
        rig.read(Reading::OpenInNewTab(rig.root().at(row)));
        let alone = rig.front.firestore_tab().unwrap().0;
        let there = |rig: &Rig| {
            [
                !rig.shows(tab).rows().get(1).unwrap().is_deleted(),
                rig.listed_at(tab, "0/orders").contains(" o01 "),
                rig.front.firestore.document(alone).unwrap().row().is_some(),
            ]
        };
        for path in [row, deep] {
            rig.lands("(default)", path, Now::Is(version(5, LATER)));
            rig.lands("(default)", path, Now::Gone(Some(time(THEN))));
        }
        assert_eq!(there(&rig), [true; 3]);
        assert_eq!(rig.n_at(tab, "0/orders", 1), 5);
        // The deletion of the version that is shown, or of a later one, is one of it.
        for path in [row, deep] {
            rig.lands("(default)", path, Now::Gone(Some(time(LATER))));
        }
        assert_eq!(there(&rig), [false; 3]);
    }

    #[test]
    fn that_comes_with_a_page_is_not_taken_for_the_one_that_was_deleted_before_it() {
        covers!("FS-205");
        let (mut rig, tab) = two_pages();
        rig.read(Reading::PreviousInTab(tab));
        rig.ask(Reading::MoreInTab(tab));
        rig.spawner.run_until_stalled();
        rig.lands("(default)", "users/z09", Now::Is(version(5, LATER)));
        rig.lands("(default)", "users/z09", Now::Gone(Some(time(THEN))));
        rig.settle();
        let row = rig.shows(tab).rows().get(11).unwrap();
        assert_eq!((&*row.id, row.is_deleted()), ("z09", false));
        assert_eq!(row.fields.get("n"), Some(&Value::Integer(5)));
    }

    /// `users/bo` as another client writes it at [`WRITTEN`], and the read of `asked` on its way that
    /// finds that; then a read that did not find it at `missed`. Whether it is there at the end, of
    /// the rows of `tab` and of the tab `alone`.
    fn missed(
        rig: &mut Rig,
        asked: Reading,
        missed: Option<&str>,
        (tab, alone): (TabId, TabId),
    ) -> [bool; 2] {
        let fields = json!({"n": {"integerValue": "4"}});
        let documents = std::sync::Arc::clone(&rig.network.documents);
        documents
            .lock()
            .unwrap()
            .change("(default)", "users/bo", fields);
        rig.ask(asked);
        rig.spawner.run_until_stalled();
        rig.lands("(default)", "users/bo", Now::Gone(missed.map(time)));
        rig.settle();
        [
            !rig.shows(tab).rows().get(1).unwrap().is_deleted(),
            rig.front.firestore.document(alone).unwrap().row().is_some(),
        ]
    }

    /// When the first change of another client is made.
    const WRITTEN: &str = "2026-12-21T10:00:01.000001Z";
    const BEFORE: &str = "2026-12-21T10:00:00Z";

    #[test]
    fn that_was_missed_is_there_when_a_later_read_finds_it() {
        covers!("FS-205", "FS-012");
        for (at, there) in [
            (None, true),
            (Some(BEFORE), true),
            (Some(WRITTEN), false),
            (Some(LATER), false),
        ] {
            for of_rows in [true, false] {
                let (mut rig, tab) = ada(1);
                rig.read(Reading::OpenInNewTab(rig.root().at("users/bo")));
                let alone = rig.front.firestore_tab().unwrap().0;
                let asked = Reading::Refresh(if of_rows { tab } else { alone });
                let [rows, tab_of_it] = missed(&mut rig, asked, at, (tab, alone));
                let found = if of_rows { rows } else { tab_of_it };
                assert_eq!(found, there, "{at:?} {of_rows}");
                // What was read before it was written anew is of the one that is gone.
                let other = if of_rows { tab_of_it } else { rows };
                assert_eq!(other, at.is_none(), "{at:?} {of_rows}");
            }
        }
    }

    #[test]
    fn that_was_missed_is_there_when_a_later_page_below_holds_it() {
        covers!("FS-205", "FS-012");
        for (at, listed) in [
            (None, "o00"),
            (Some(BEFORE), "o00"),
            (Some(WRITTEN), "(o00)"),
            (Some(LATER), "(o00)"),
        ] {
            let (mut rig, tab) = ada(1);
            rig.load(tab, "0");
            let path = "users/ada/orders/o00";
            let documents = std::sync::Arc::clone(&rig.network.documents);
            let fields = json!({"n": {"integerValue": "4"}});
            documents.lock().unwrap().change("(default)", path, fields);
            rig.ask(Reading::Tree(tab, TreeDeed::Load(None, node("0/orders"))));
            rig.spawner.run_until_stalled();
            rig.lands("(default)", path, Now::Gone(at.map(time)));
            rig.settle();
            assert_eq!(rig.listed_at(tab, "0/orders"), listed, "{at:?}");
        }
    }

    const AFTER: &str = "2026-12-24T00:00:00Z";

    #[test]
    fn that_was_missed_stays_gone_when_an_older_version_is_told_late() {
        covers!("FS-205", "FS-012");
        // Whether a page is on its way, which is told of it as well.
        for asked in [false, true] {
            let (mut rig, tab) = ada(12);
            rig.load(tab, "0");
            rig.load(tab, "0/orders");
            let (row, deep) = ("users/bo", "users/ada/orders/o01");
            rig.read(Reading::OpenInNewTab(rig.root().at(row)));
            let alone = rig.front.firestore_tab().unwrap().0;
            let there = |rig: &Rig| {
                [
                    !rig.shows(tab).rows().get(1).unwrap().is_deleted(),
                    rig.listed_at(tab, "0/orders").contains(" o01 "),
                    rig.front.firestore.document(alone).unwrap().row().is_some(),
                ]
            };
            if asked {
                rig.ask(Reading::Tree(tab, TreeDeed::Load(None, node("0/orders"))));
                rig.ask(Reading::Refresh(alone));
                rig.spawner.run_until_stalled();
            }
            for path in [row, deep] {
                rig.lands("(default)", path, Now::Gone(Some(time(LATER))));
                for at in [THEN, LATER] {
                    rig.lands("(default)", path, Now::Is(version(5, at)));
                }
            }
            assert_eq!(there(&rig), [false; 3], "{asked}");
            rig.settle();
            assert_eq!(there(&rig), [false; 3], "{asked}");
            // What is peeked at in the row knows the same.
            rig.front.workspace.focus(tab);
            let spot = rig.root().at(row);
            rig.read(Reading::Peek {
                spot,
                line: None,
                told: false,
            });
            rig.lands("(default)", row, Now::Is(version(5, THEN)));
            let peek = rig.front.firestore.peek().unwrap();
            assert!(peek.shown_document().unwrap().row().is_none(), "{asked}");
            for path in [row, deep] {
                rig.lands("(default)", path, Now::Is(version(6, AFTER)));
            }
            assert_eq!(there(&rig), [true; 3], "{asked}");
            assert_eq!(rig.n_at(tab, "0/orders", 1), 6);
        }
    }

    #[test]
    fn that_its_own_tab_missed_stays_gone_when_an_older_version_is_told_late() {
        covers!("FS-205", "FS-007");
        let (mut rig, _) = ada(1);
        rig.read(Reading::OpenInNewTab(rig.root().at("users/nobody")));
        let tab = rig.front.firestore_tab().unwrap().0;
        let there = |rig: &Rig| rig.front.firestore.document(tab).unwrap().row().is_some();
        assert!(!there(&rig));
        // What is peeked at in the tab knows the same.
        rig.read(Reading::Peek {
            spot: rig.root().at("users/nobody"),
            line: None,
            told: false,
        });
        rig.lands(
            "(default)",
            "users/nobody",
            Now::Is(version(5, "2026-12-18T00:00:00Z")),
        );
        assert!(!there(&rig), "it was read after that was written");
        let peek = rig.front.firestore.peek().unwrap();
        assert!(peek.shown_document().unwrap().row().is_none());
        rig.lands("(default)", "users/nobody", Now::Is(version(5, LATER)));
        assert!(there(&rig));
    }

    #[test]
    fn that_was_missed_and_never_shown_does_not_appear_when_an_older_version_is_told_late() {
        covers!("FS-205", "FS-012");
        let (mut rig, tab) = ada(12);
        rig.load(tab, "0");
        rig.load(tab, "0/orders");
        // While pages are on their way, which may bring them.
        rig.ask(Reading::Refresh(tab));
        rig.ask(Reading::Tree(tab, TreeDeed::Load(None, node("0/orders"))));
        rig.spawner.run_until_stalled();
        let there = |rig: &Rig| {
            let ids: Vec<String> = rig
                .shows(tab)
                .rows()
                .iter()
                .map(|it| it.id.clone())
                .collect();
            let deep = rig.listed_at(tab, "0/orders");
            [ids.contains(&"az".to_owned()), deep.contains(" o011 ")]
        };
        let both = ["users/az", "users/ada/orders/o011"];
        for path in both {
            rig.lands("(default)", path, Now::Gone(Some(time(LATER))));
            rig.lands("(default)", path, Now::Is(version(5, THEN)));
        }
        assert_eq!(there(&rig), [false; 2]);
        for path in both {
            rig.lands("(default)", path, Now::Is(version(5, AFTER)));
        }
        assert_eq!(there(&rig), [true; 2]);
    }

    /// No page is on its way that would be told of it.
    #[test]
    fn that_was_missed_and_never_shown_stays_away_while_nothing_is_read() {
        covers!("FS-205", "FS-012");
        for too_many in [false, true] {
            let (mut rig, tab) = ada(1);
            rig.load(tab, "0");
            rig.load(tab, "0/orders");
            if too_many {
                // As when more was changed than is remembered for the pages that follow.
                let path = DocumentPath::from_text("users/bo").unwrap();
                let spot = rig.root().at("users/bo");
                let collection = rig.front.firestore.collection_mut(tab).unwrap();
                collection.lost(&spot, &path);
            }
            // The navigator lists the same collection.
            rig.read(Reading::List(rig.root().at("users"), None));
            let there = |rig: &Rig| {
                let rows = rig.shows(tab).rows();
                let listed = rig.front.firestore.listed(&rig.root().at("users")).unwrap();
                let mut entries = listed.entries().iter();
                [
                    rows.iter().any(|it| it.id == "az"),
                    rig.listed_at(tab, "0/orders").contains("o011"),
                    rig.listed_at(tab, "0").contains("extra"),
                    entries.any(|entry| entry.spot.id() == "az"),
                ]
            };
            let both = ["users/az", "users/ada/orders/o011", "users/ada/extra/e"];
            for path in both {
                rig.lands("(default)", path, Now::Gone(Some(time(LATER))));
                for at in [THEN, LATER] {
                    rig.lands("(default)", path, Now::Is(version(5, at)));
                }
            }
            assert_eq!(there(&rig), [false; 4], "{too_many}");
            for path in both {
                rig.lands("(default)", path, Now::Is(version(6, AFTER)));
            }
            assert_eq!(there(&rig), [true; 4], "{too_many}");
        }
    }

    /// Of what the navigator lists the time is known at which it was written.
    #[test]
    fn that_the_navigator_lists_goes_and_comes_as_the_later_answer_says() {
        covers!("FS-205");
        let (mut rig, _) = ada(1);
        let users = rig.root().at("users");
        let there = |rig: &Rig, id: &str| {
            let listed = rig.front.firestore.listed(&rig.root().at("users")).unwrap();
            listed.entries().iter().any(|entry| entry.spot.id() == id)
        };
        // Missed while the first page is on its way that has it as it was.
        for asked in ["for the first time", "again"] {
            rig.ask(Reading::List(users.clone(), None));
            rig.spawner.run_until_stalled();
            rig.lands("(default)", "users/bo", Now::Gone(Some(time(THEN))));
            rig.settle();
            assert!(there(&rig, "ada") && !there(&rig, "bo"), "{asked}");
            rig.lands("(default)", "users/bo", Now::Is(version(5, WRITTEN)));
            assert!(!there(&rig, "bo"), "{asked}: it was written before that");
        }
        // Written anew, and the old deletion is told after that.
        rig.lands("(default)", "users/bo", Now::Is(version(6, LATER)));
        rig.lands("(default)", "users/bo", Now::Gone(Some(time(THEN))));
        assert!(there(&rig, "bo"));
        // The same for one that was written before it was listed.
        rig.other_writes("users/cy", json!({}));
        rig.other_writes("users/cy", json!({}));
        rig.read(Reading::List(users, None));
        rig.lands("(default)", "users/cy", Now::Gone(Some(time(BEFORE))));
        assert!(there(&rig, "cy"));
        rig.lands("(default)", "users/cy", Now::Gone(Some(time(AFTER))));
        assert!(!there(&rig, "cy"));
    }

    /// The page on its way was read before the document was written, which was missed after that.
    #[test]
    fn that_was_missed_during_a_refresh_stays_away_after_it() {
        covers!("FS-205", "FS-012");
        for too_many in [false, true] {
            let (mut rig, tab) = ada(1);
            rig.ask(Reading::Refresh(tab));
            rig.spawner.run_until_stalled();
            rig.lands("(default)", "users/az", Now::Gone(Some(time(LATER))));
            if too_many {
                let path = DocumentPath::from_text("users/bo").unwrap();
                let spot = rig.root().at("users/bo");
                let collection = rig.front.firestore.collection_mut(tab).unwrap();
                collection.lost(&spot, &path);
            }
            rig.settle();
            let there = |rig: &Rig| rig.shows(tab).rows().iter().any(|it| it.id == "az");
            rig.lands("(default)", "users/az", Now::Is(version(5, THEN)));
            assert!(!there(&rig), "{too_many}");
            rig.lands("(default)", "users/az", Now::Is(version(6, AFTER)));
            assert!(there(&rig), "{too_many}");
        }
    }

    /// What the rest of a page would hold is not known, and what is in the part that came is.
    #[test]
    fn that_a_page_that_broke_off_did_not_find_does_not_appear_when_it_is_told_late() {
        covers!("FS-205");
        let mut rig = Rig::new();
        for path in ["users/ada", "users/bo", "users/cy"] {
            rig.put(path, json!({}));
        }
        // From the first change on, a read has the time of the last.
        rig.other_writes("users/dee", json!({}));
        rig.mood(Mood::Breaks(2));
        let tab = rig.open("users");
        let ids = |rig: &Rig| {
            let rows = rig.shows(tab).rows().iter();
            rows.map(|it| it.id.clone()).collect::<Vec<_>>()
        };
        assert_eq!(ids(&rig), ["ada", "bo"]);
        for path in ["users/az", "users/cy"] {
            rig.lands("(default)", path, Now::Is(version(5, BEFORE)));
        }
        assert_eq!(ids(&rig), ["ada", "bo"]);
        rig.lands("(default)", "users/az", Now::Is(version(6, LATER)));
        assert_eq!(ids(&rig), ["ada", "az", "bo"]);
    }

    /// What was told while the navigator lists documents holds over a list that is from before it.
    #[test]
    fn that_was_written_while_it_is_listed_is_in_the_list_that_comes() {
        covers!("FS-205", "FS-012");
        let (mut rig, _) = ada(1);
        let users = rig.root().at("users");
        let there = |rig: &Rig, place: &Spot, id: &str| {
            let listed = rig.front.firestore.listed(place).unwrap();
            listed.entries().iter().any(|entry| entry.spot.id() == id)
        };
        for asked in ["for the first time", "again"] {
            rig.ask(Reading::List(users.clone(), None));
            rig.spawner.run_until_stalled();
            rig.lands("(default)", "users/new", Now::Is(version(5, LATER)));
            rig.lands("(default)", "users/went", Now::Is(version(5, THEN)));
            rig.lands("(default)", "users/went", Now::Gone(Some(time(LATER))));
            rig.lands(
                "(default)",
                "users/ada/deeper/x",
                Now::Is(version(5, LATER)),
            );
            rig.settle();
            assert!(there(&rig, &users, "new"), "{asked}");
            assert!(!there(&rig, &users, "went"), "{asked}");
            assert!(!there(&rig, &users, "x"), "{asked}");
        }
        // One that was told before the list was asked for says nothing against it.
        rig.read(Reading::List(users.clone(), None));
        assert!(!there(&rig, &users, "new"));
        // A collection comes with its first document.
        let root = rig.root();
        rig.read(Reading::List(root.clone(), None));
        rig.ask(Reading::List(root.clone(), None));
        rig.spawner.run_until_stalled();
        rig.lands("(default)", "fresh/one", Now::Is(version(5, LATER)));
        rig.settle();
        assert!(there(&rig, &root, "fresh"));
    }

    /// An older version that is told while the list is on its way does not make its entry older: a
    /// deletion from before the list was read removes nothing then.
    #[test]
    fn that_is_listed_as_it_was_written_last_whatever_older_version_is_told_meanwhile() {
        covers!("FS-205", "FS-012");
        let (mut rig, _) = ada(1);
        rig.other_writes("users/bo", json!({}));
        let users = rig.root().at("users");
        let there = |rig: &Rig| {
            let listed = rig.front.firestore.listed(&rig.root().at("users")).unwrap();
            listed.entries().iter().any(|entry| entry.spot.id() == "bo")
        };
        rig.ask(Reading::List(users, None));
        rig.spawner.run_until_stalled();
        rig.lands("(default)", "users/bo", Now::Is(version(5, BEFORE)));
        rig.settle();
        assert!(there(&rig));
        let missed = "2026-12-21T10:00:00.500000Z";
        rig.lands("(default)", "users/bo", Now::Gone(Some(time(missed))));
        assert!(there(&rig), "it was written since");
        rig.lands("(default)", "users/bo", Now::Gone(Some(time(LATER))));
        assert!(!there(&rig));
    }

    /// What is told while a list is on its way is remembered up to a limit, and what is told again
    /// of one of these is taken in beyond it.
    #[test]
    fn that_are_told_of_while_they_are_listed_are_remembered_up_to_a_limit() {
        covers!("FS-205");
        let (mut rig, _) = ada(1);
        let users = rig.root().at("users");
        rig.ask(Reading::List(users.clone(), None));
        rig.spawner.run_until_stalled();
        let more = 5;
        for at in 0..REMEMBERED_CHANGES + more {
            let path = format!("users/a{at:05}");
            rig.lands("(default)", &path, Now::Is(version(5, THEN)));
        }
        let gone = Now::Gone(Some(time(LATER)));
        rig.lands("(default)", "users/a00000", gone);
        rig.settle();
        let listed = rig.front.firestore.listed(&users).unwrap();
        let told = listed.entries().iter();
        let told = told.filter(|entry| entry.spot.id().starts_with("a0"));
        assert_eq!(told.count(), REMEMBERED_CHANGES - 1);
    }

    #[test]
    fn that_was_missed_before_a_refresh_does_not_come_with_an_older_list() {
        covers!("FS-205", "FS-012");
        let (mut rig, _) = ada(1);
        let users = rig.root().at("users");
        let there = |rig: &Rig, id: &str| {
            let listed = rig.front.firestore.listed(&rig.root().at("users")).unwrap();
            listed.entries().iter().any(|entry| entry.spot.id() == id)
        };
        rig.read(Reading::List(users.clone(), None));
        assert!(there(&rig, "bo"));
        rig.lands("(default)", "users/bo", Now::Gone(Some(time(THEN))));
        for _ in 0..2 {
            rig.read(Reading::List(users.clone(), None));
            assert!(!there(&rig, "bo"), "the version was written before that");
        }
    }

    #[test]
    fn that_is_listed_without_its_time_goes_when_it_is_missed_meanwhile() {
        covers!("FS-205");
        let (mut rig, _) = ada(1);
        rig.network.documents.lock().unwrap().undated = true;
        let users = rig.root().at("users");
        let there = |rig: &Rig, id: &str| {
            let listed = rig.front.firestore.listed(&rig.root().at("users")).unwrap();
            listed.entries().iter().any(|entry| entry.spot.id() == id)
        };
        for asked in ["for the first time", "again"] {
            rig.ask(Reading::List(users.clone(), None));
            rig.spawner.run_until_stalled();
            rig.lands("(default)", "users/bo", Now::Gone(Some(time(THEN))));
            rig.settle();
            assert!(there(&rig, "ada") && !there(&rig, "bo"), "{asked}");
        }
        // A list that is asked for after that knows better.
        rig.read(Reading::List(users, None));
        assert!(there(&rig, "bo"));
    }

    #[test]
    fn that_a_refresh_did_not_find_does_not_appear_when_an_older_version_is_told_late() {
        covers!("FS-205", "FS-012");
        let (mut rig, tab) = ada(1);
        rig.put("users/az", json!({"n": {"integerValue": "5"}}));
        let documents = std::sync::Arc::clone(&rig.network.documents);
        documents.lock().unwrap().remove("(default)", "users/az");
        // From the first change on, a read has the time of the last.
        rig.other_writes("users/zz", json!({}));
        rig.read(Reading::Refresh(tab));
        let there = |rig: &Rig| rig.shows(tab).rows().iter().any(|it| it.id == "az");
        for at in ["2026-12-19T00:00:00Z", WRITTEN] {
            rig.lands("(default)", "users/az", Now::Is(version(5, at)));
            assert!(!there(&rig), "{at}");
        }
        rig.lands("(default)", "users/az", Now::Is(version(6, LATER)));
        assert!(there(&rig));
    }

    /// A read that is on its way goes on when something older is told, and says how it is.
    #[test]
    fn that_is_being_read_is_what_the_read_finds_whatever_is_told_meanwhile() {
        covers!("FS-205", "FS-012");
        const NOW: &str = "2026-12-21T10:00:02.000001Z";
        for (told, n) in [
            (vec![Now::Is(version(5, BEFORE))], Some(4)),
            (
                vec![Now::Is(version(5, BEFORE)), Now::Gone(Some(time(WRITTEN)))],
                Some(4),
            ),
            (vec![Now::Gone(Some(time(NOW)))], None),
            (vec![Now::Is(version(5, LATER))], Some(5)),
            (
                vec![Now::Is(version(5, LATER)), Now::Gone(Some(time(AFTER)))],
                None,
            ),
        ] {
            let (mut rig, _) = ada(1);
            rig.read(Reading::OpenInNewTab(rig.root().at("users/bo")));
            let tab = rig.front.firestore_tab().unwrap().0;
            for n in ["3", "4"] {
                rig.other_writes("users/bo", json!({"n": {"integerValue": n}}));
            }
            rig.ask(Reading::Refresh(tab));
            rig.spawner.run_until_stalled();
            for now in told {
                rig.lands("(default)", "users/bo", now);
            }
            let document = |rig: &Rig| rig.front.firestore.document(tab).unwrap().is_loading();
            assert!(document(&rig), "the read goes on");
            rig.settle();
            assert!(!document(&rig));
            let row = rig.front.firestore.document(tab).unwrap().row();
            let found = row.and_then(|row| row.fields.get("n").cloned());
            assert_eq!(found, n.map(Value::Integer));
        }
    }

    /// The clock of an emulator can have been set back since the document was missed or read.
    #[test]
    fn that_is_read_anew_is_shown_whatever_was_known_before_the_read() {
        covers!("FS-205", "FS-012");
        for known in [Now::Gone(Some(time(AFTER))), Now::Is(version(9, AFTER))] {
            let (mut rig, _) = ada(1);
            rig.read(Reading::OpenInNewTab(rig.root().at("users/bo")));
            let tab = rig.front.firestore_tab().unwrap().0;
            rig.lands("(default)", "users/bo", known);
            rig.other_writes("users/bo", json!({"n": {"integerValue": "4"}}));
            rig.read(Reading::Refresh(tab));
            let n = |rig: &Rig| {
                let row = rig.front.firestore.document(tab).unwrap().row();
                row.and_then(|row| row.fields.get("n").cloned())
            };
            assert_eq!(n(&rig), Some(Value::Integer(4)));
            // Nor is that known any more to what is told later.
            rig.lands("(default)", "users/bo", Now::Is(version(5, THEN)));
            assert_eq!(n(&rig), Some(Value::Integer(5)));
        }
    }

    /// What is known of one document: when its version was written, with its number, and when it was
    /// missed last.
    #[derive(Clone, Copy, Default)]
    struct Knows {
        written: Option<(Timestamp, i64)>,
        gone: Option<Timestamp>,
    }

    impl Knows {
        fn hears(&mut self, fact: Fact) {
            match fact {
                Ok(written) => self.written = self.written.max(Some(written)),
                Err(gone) => self.gone = self.gone.max(Some(gone)),
            }
        }

        fn shows(self) -> Option<i64> {
            let (written, n) = self.written?;
            (Some(written) > self.gone).then_some(n)
        }
    }

    /// A document as it was found once: written then, with that number, or missing then.
    type Fact = Result<(Timestamp, i64), Timestamp>;

    /// Reads, changes, deletions, refusals and late answers in any order: the listing and the tab of
    /// a document show what is latest of all that they were told or read.
    #[test]
    fn is_shown_as_the_latest_that_is_known_of_it_whatever_comes_late() {
        covers!("FS-205", "FS-012");
        const PATHS: [&str; 3] = ["users/bo", "users/az", "users/ada/orders/o011"];
        for seed in 0..60_u32 {
            let mut state = seed.wrapping_mul(2_654_435_761).wrapping_add(1);
            let mut roll = |below: u32| {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                state % below
            };
            let (mut rig, tab) = ada(1);
            rig.load(tab, "0");
            rig.load(tab, "0/orders");
            let alone = PATHS.map(|path| {
                rig.read(Reading::OpenInNewTab(rig.root().at(path)));
                rig.front.firestore_tab().unwrap().0
            });
            let documents = std::sync::Arc::clone(&rig.network.documents);
            let first = time("2026-12-19T00:00:00Z");
            let mut facts: [Vec<Fact>; 3] =
                [vec![Ok((first, 1))], vec![Err(first)], vec![Err(first)]];
            // Of the listing, or what is below it, and of the tab of each.
            let mut known = [[Knows::default(); 2]; 3];
            for (known, facts) in known.iter_mut().zip(&facts) {
                for view in known {
                    view.hears(facts[0]);
                }
            }
            let mut changes = 0;
            for step in 0..40 {
                let which = usize::try_from(roll(3)).unwrap();
                let path = PATHS[which];
                match roll(8) {
                    0 | 1 => {
                        changes += 1;
                        let fields = json!({"n": {"integerValue": (100 + changes).to_string()}});
                        documents.lock().unwrap().change("(default)", path, fields);
                        let at = time(&format!("2026-12-21T10:00:{changes:02}.000001Z"));
                        facts[which].push(Ok((at, 100 + changes)));
                    }
                    2 => {
                        changes += 1;
                        let mut documents = documents.lock().unwrap();
                        documents.remove("(default)", path);
                        documents.change("(default)", "clock/c", json!({}));
                        let at = time(&format!("2026-12-21T10:00:{changes:02}.000001Z"));
                        facts[which].push(Err(at));
                    }
                    3..=5 => {
                        let count = u32::try_from(facts[which].len()).unwrap();
                        let fact = facts[which][usize::try_from(roll(count)).unwrap()];
                        let now = match fact {
                            Ok((at, n)) => {
                                let mut now = version(n, THEN);
                                now.updated = at;
                                Now::Is(now)
                            }
                            Err(at) => Now::Gone(Some(at)),
                        };
                        rig.lands("(default)", path, now);
                        for view in &mut known[which] {
                            view.hears(fact);
                        }
                    }
                    6 => {
                        // The listing is read anew, or the tab, and something is told meanwhile.
                        let of_rows = which == 0;
                        let refused = roll(4) == 0;
                        if refused {
                            documents.lock().unwrap().mood = Mood::Refuses;
                        }
                        let refreshed = if of_rows { tab } else { alone[which] };
                        rig.ask(Reading::Refresh(refreshed));
                        rig.spawner.run_until_stalled();
                        documents.lock().unwrap().mood = Mood::Answers;
                        let latest = match changes {
                            0 => first,
                            _ => time(&format!("2026-12-21T10:00:{changes:02}.000001Z")),
                        };
                        let read = facts.each_ref().map(|facts| match facts[facts.len() - 1] {
                            Ok(written) => Ok(written),
                            Err(_) => Err(latest),
                        });
                        let told = usize::try_from(roll(3)).unwrap();
                        let count = u32::try_from(facts[told].len()).unwrap();
                        let fact = facts[told][usize::try_from(roll(count)).unwrap()];
                        let now = match fact {
                            Ok((at, n)) => {
                                let mut now = version(n, THEN);
                                now.updated = at;
                                Now::Is(now)
                            }
                            Err(at) => Now::Gone(Some(at)),
                        };
                        rig.lands("(default)", PATHS[told], now);
                        for view in &mut known[told] {
                            view.hears(fact);
                        }
                        rig.settle();
                        if refused {
                            continue;
                        }
                        if of_rows {
                            known[0][0].hears(read[0]);
                            known[1][0].hears(read[1]);
                            // What is below the documents went with them, and is read again: a page
                            // of a listing does not say when it was read.
                            known[2][0] = Knows::default();
                            if let Ok(written) = read[2] {
                                known[2][0].hears(Ok(written));
                            }
                            rig.load(tab, "0");
                            rig.load(tab, "0/orders");
                        } else {
                            known[which][1].hears(read[which]);
                        }
                    }
                    _ => {}
                }
                for (at, path) in PATHS.iter().enumerate() {
                    let id = path.rsplit('/').next().unwrap();
                    let of_row = |row: &DataRow| match row.fields.get("n") {
                        Some(Value::Integer(n)) if !row.is_deleted() => Some(*n),
                        _ => None,
                    };
                    let rows = rig.shows(tab).rows().iter();
                    let of_rows = rows.filter(|row| row.id == id).find_map(|row| of_row(row));
                    let children = rig.shows(tab).children();
                    let below = match children.get(node("0/orders").steps()) {
                        Some(Lazy::Rows { rows, .. }) => rows
                            .iter()
                            .filter(|row| row.id == id)
                            .find_map(|row| of_row(row)),
                        _ => None,
                    };
                    let shown = [
                        if at == 2 { below } else { of_rows },
                        rig.front
                            .firestore
                            .document(alone[at])
                            .unwrap()
                            .row()
                            .and_then(of_row),
                    ];
                    let expected = known[at].map(Knows::shows);
                    assert_eq!(shown, expected, "{path}, seed {seed}, step {step}");
                }
            }
        }
    }

    #[test]
    fn that_is_missed_is_gone_in_the_version_that_a_page_on_its_way_has_whatever_was_noted() {
        covers!("FS-205", "FS-012");
        for noted in [false, true] {
            let (mut rig, tab) = ada(1);
            let of_bo = rig.shows(tab).rows().get(1).unwrap();
            let shown = Version::of_row(of_bo).unwrap();
            rig.other_writes("users/bo", json!({"n": {"integerValue": "4"}}));
            rig.ask(Reading::Refresh(tab));
            rig.spawner.run_until_stalled();
            if noted {
                // The page is known to come after this one.
                rig.lands("(default)", "users/bo", Now::Is(shown));
            }
            rig.lands("(default)", "users/bo", Now::Gone(Some(time(LATER))));
            rig.settle();
            let row = rig.shows(tab).rows().get(1).unwrap();
            assert_eq!(row.fields.get("n"), Some(&Value::Integer(4)));
            assert!(row.is_deleted(), "{noted}");
        }
    }

    #[test]
    fn is_deleted_at_both_nodes_when_one_of_them_knows_that() {
        covers!("FS-205");
        for of_rows in [true, false] {
            let (mut rig, tab) = apart(false);
            rig.read(Reading::MoreInTab(tab));
            rig.load(tab, "9/c");
            assert_eq!(at_both(&rig, tab), [Some(1); 4]);
            let mut above = DataRow::clone(rig.shows(tab).rows().get(10).unwrap());
            let children = rig.shows(tab).children();
            let Some(Lazy::Rows { rows, .. }) = children.get(node("9/c").steps()) else {
                panic!("nothing is loaded there");
            };
            let mut deeper = DataRow::clone(rows.get(0).unwrap());
            let (gone, there) = if of_rows {
                (&mut above, &mut deeper)
            } else {
                (&mut deeper, &mut above)
            };
            gone.mark = Some(Mark::Deleted);
            gone.gone = Some(time(LATER));
            // The other one has a later version, from before it was missed.
            there.metadata[1] = Some(MetaValue::Value(Value::Timestamp(time(THEN))));
            let collection = rig.front.firestore.collection_mut(tab).unwrap();
            collection.agree_on(10, above, deeper);
            assert_eq!(at_both(&rig, tab), [None; 4], "{of_rows}");
            assert_eq!(rig.listed_at(tab, "9/c"), "(x)");
            // The row that is told so is a path without a document to what acts on the rows.
            let missing = rig.shows(tab).missing();
            assert_eq!(missing.contains(&10), !of_rows);
            // Both know since when: that version is told late, and brings neither back.
            rig.lands("(default)", "c/a/c/x", Now::Is(version(5, THEN)));
            assert_eq!(at_both(&rig, tab), [None; 4], "{of_rows}");
            assert_eq!(rig.listed_at(tab, "9/c"), "(x)");
        }
    }

    #[test]
    fn is_not_given_for_a_later_row_that_holds_some_of_its_fields() {
        covers!("FS-205", "FS-140");
        let (mut rig, tab) = apart(false);
        rig.change(tab, |form| {
            let id = form.add_field();
            form.set_text(id, "n");
        });
        rig.read(Reading::Run(tab));
        assert!(rig.shows(tab).is_partial());
        rig.load(tab, "9");
        rig.load(tab, "9/c");
        let spot = rig.root().at("c/a/c/x");
        assert!(!rig.front.firestore.held(tab, &spot).unwrap().partial);
        assert!(rig.front.firestore.known_in(tab, None, &spot).is_some());
        let path = DocumentPath::from_text("c/a/c/x").unwrap();
        let collection = rig.front.firestore.collection_mut(tab).unwrap();
        collection.lost(&spot, &path);
        writes(&rig, "2");
        rig.read(Reading::MoreInTab(tab));
        assert_eq!(rig.ids(tab).last().unwrap(), "c/a/c/x");
        // The row is no document, so what is below stays as it was, and stands for none any more.
        assert_eq!(rig.n_at(tab, "9/c", 0), 1);
        assert!(rig.front.firestore.held(tab, &spot).unwrap().partial);
        assert!(rig.front.firestore.known_in(tab, None, &spot).is_none());
    }

    #[test]
    fn that_was_deleted_stays_so_until_it_is_there_again() {
        covers!("FS-205");
        for rows_first in [true, false] {
            // An answer from before the deletion comes after it.
            let (mut rig, tab) = apart(!rows_first);
            loads(&mut rig, tab, rows_first);
            rig.settle();
            loads(&mut rig, tab, !rows_first);
            rig.spawner.run_until_stalled();
            let spot = rig.root().at("c/a/c/x");
            let path = DocumentPath::from_text("c/a/c/x").unwrap();
            let collection = rig.front.firestore.collection_mut(tab).unwrap();
            collection.landed(&spot, &path, None, Some(time(LATER)));
            rig.settle();
            assert_eq!(at_both(&rig, tab), [None; 4], "{rows_first}");

            // Another client creates it again, and only one of the two is read after that.
            let (mut rig, tab) = apart(!rows_first);
            loads(&mut rig, tab, rows_first);
            rig.settle();
            rig.deletes_at(tab, "c/a/c/x");
            writes(&rig, "3");
            loads(&mut rig, tab, !rows_first);
            rig.settle();
            assert_eq!(at_both(&rig, tab), [Some(3); 4], "{rows_first}");
            let collection = rig.shows(tab);
            assert!(collection.missing().is_empty());
        }
    }

    #[test]
    fn stays_at_the_node_that_is_left_when_the_page_of_the_other_is_taken_out() {
        covers!("FS-044", "FS-005", "FS-140");
        let mut rig = Rig::new();
        let one = || json!({"n": {"integerValue": "1"}});
        rig.put("c/a", one());
        // `c/a/c/x` is the last of twelve, on the second page.
        for at in 0..10 {
            rig.put(&format!("c/a/c/b{at}"), one());
        }
        rig.put("c/a/c/x", one());
        rig.put("c/a/c/x/lines/one", one());
        rig.put("c/z", one());
        rig.put("c/z/lines/one", one());
        rig.set("behavior.firestore_page_size", 10);
        rig.read(Reading::OpenGroup(rig.root().at("c")));
        let tab = rig.front.firestore_tab().unwrap().0;
        rig.read(Reading::MoreInTab(tab));
        let ids = rig.ids(tab);
        assert_eq!((ids.len(), &*ids[11], &*ids[12]), (13, "c/a/c/x", "c/z"));
        for steps in ["11", "11/lines", "12", "0", "0/c", "0/c"] {
            rig.load(tab, steps);
        }
        assert_eq!(rig.listed_at(tab, "0/c/10/lines"), "one");
        rig.forget();
        rig.read(Reading::PreviousInTab(tab));
        assert_eq!(rig.listed_at(tab, "0/c/10/lines"), "one");
        assert_eq!(rig.listed_at(tab, "11/lines"), "not loaded");
        rig.read(Reading::MoreInTab(tab));
        assert_eq!(rig.sent(), 1);
        // It is below the row again; what had no other place is read anew.
        assert_eq!(rig.listed_at(tab, "11/lines"), "one");
        assert_eq!(rig.listed_at(tab, "12"), "not loaded");
    }

    #[test]
    fn that_is_loaded_by_hand_meanwhile_is_expanded_too() {
        covers!("FS-005");
        // Of one page, which is all there is by its turn, and of two, of which one has come.
        for count in [3, 12] {
            let (mut rig, tab) = ada(count);
            rig.put("users/ada/orders/o00/lines/one", json!({}));
            rig.load(tab, "0");
            // It begins with the notes, and the orders wait for their turn.
            rig.ask(Reading::Tree(
                tab,
                TreeDeed::ExpandAll(None, node("0"), 100),
            ));
            rig.ask(Reading::Tree(tab, TreeDeed::Load(None, node("0/orders"))));
            while rig.shows(tab).is_loading_below() {
                rig.settle();
            }
            assert!(rig.told().contains("is loaded and expanded"));
            let last = format!("0/orders/{}", count - 1);
            assert_eq!(rig.listed_at(tab, &last), "", "{count}");
            assert_eq!(rig.listed_at(tab, "0/orders/0/lines"), "one", "{count}");
            assert!(rig.is_open(tab, "0/orders/0/lines") && rig.is_open(tab, &last));
        }
    }

    /// As [`ada`], with ten documents more: `users/z07` is on the second page, with the
    /// collection `orders` of three below it, the first of which cannot be read.
    fn two_pages() -> (Rig, TabId) {
        let (mut rig, tab) = ada(3);
        for at in 0..10 {
            rig.put(
                &format!("users/z{at:02}"),
                json!({"n": {"integerValue": "1"}}),
            );
        }
        for at in 0..3 {
            let path = format!("users/z09/orders/o{at:02}");
            rig.put(&path, json!({"n": {"integerValue": "1"}}));
        }
        rig.put("users/z09/orders/odd", json!({"x": {"laterValue": 1}}));
        rig.read(Reading::Refresh(tab));
        rig.read(Reading::MoreInTab(tab));
        assert_eq!(rig.shows(tab).rows().len(), 12);
        rig.forget();
        (rig, tab)
    }

    #[test]
    fn goes_with_the_page_of_its_document_and_is_read_anew_when_that_comes_again() {
        covers!("FS-044", "FS-005", "FS-205", "SEC-061");
        let (mut rig, tab) = two_pages();
        for steps in ["0", "0/orders", "11", "11/orders"] {
            rig.load(tab, steps);
        }
        let open = &mut rig.front.firestore.collection_mut(tab).unwrap().looks.open;
        open.extend(["0", "0/orders", "11", "11/orders"].map(node));
        assert_eq!(rig.listed_at(tab, "11/orders"), "o00 o01 o02");
        assert!(rig.shows(tab).why_not_all().is_some());
        rig.wants(tab, "users/z09/orders/o01", "9");
        rig.deletes_at(tab, "users/ada/orders/o00");
        rig.forget();
        rig.read(Reading::PreviousInTab(tab));
        assert_eq!(rig.sent(), 0);
        // What is below the page that stays is as it was, and nothing speaks for what went.
        assert_eq!(rig.listed_at(tab, "0/orders"), "(o00) o01 o02");
        assert_eq!(rig.listed_at(tab, "11/orders"), "not loaded");
        assert!(rig.is_open(tab, "0/orders") && !rig.is_open(tab, "11/orders"));
        assert!(rig.shows(tab).why_not_all().is_none());
        // It is changed while it is out, and a document that comes before it moves its place.
        rig.makes(tab, "users", "z01-new");
        rig.read(Reading::OpenInNewTab(rig.root().at("users/z09")));
        let beside = rig.front.workspace.focused_tab().unwrap().id();
        rig.wants(beside, "users/z09", "7");
        rig.forget();
        rig.read(Reading::MoreInTab(tab));
        assert_eq!(rig.sent(), 1, "what was below is not asked for by itself");
        let row = rig.shows(tab).rows().get(12).unwrap().clone();
        assert_eq!(row.id, "z09");
        assert!(matches!(row.fields.get("n"), Some(Value::Integer(7))));
        for steps in ["11", "12", "12/orders"] {
            assert_eq!(rig.listed_at(tab, steps), "not loaded", "{steps}");
        }
        rig.load(tab, "12");
        rig.load(tab, "12/orders");
        assert_eq!(rig.listed_at(tab, "12/orders"), "o00 o01 o02");
        assert_eq!(rig.n_at(tab, "12/orders", 1), 9, "the user's own change");
        assert_eq!(rig.listed_at(tab, "0/orders"), "(o00) o01 o02");
    }

    #[test]
    fn is_not_loaded_on_for_a_page_that_was_taken_out() {
        covers!("FS-044", "FS-140");
        let (mut rig, tab) = two_pages();
        rig.ask(Reading::Tree(
            tab,
            TreeDeed::ExpandAll(None, node("11"), 100),
        ));
        rig.spawner.run_until_stalled();
        rig.front.follow();
        assert!(rig.shows(tab).expansion().is_some());
        let sent = rig.sent();
        rig.read(Reading::PreviousInTab(tab));
        assert!(rig.shows(tab).expansion().is_none());
        assert!(!rig.shows(tab).is_loading_below());
        assert_eq!(rig.sent(), sent);
        // One of a page that stays goes on.
        rig.read(Reading::MoreInTab(tab));
        rig.ask(Reading::Tree(
            tab,
            TreeDeed::ExpandAll(None, node("0"), 100),
        ));
        rig.read(Reading::PreviousInTab(tab));
        assert!(rig.told().contains("is loaded and expanded"));
        assert_eq!(rig.listed_at(tab, "0/orders"), "o00 o01 o02");
    }

    #[test]
    fn is_read_again_where_a_page_on_its_way_can_hold_it_as_it_was() {
        covers!("FS-205");
        let path = "users/ada/orders/o01";
        // In another database it is another document.
        for (database, is_this) in [("other", false), ("(default)", true)] {
            let (mut rig, tab) = ada(3);
            rig.load(tab, "0");
            rig.ask(Reading::Tree(tab, TreeDeed::Load(None, node("0/orders"))));
            rig.spawner.run_until_stalled();
            rig.forget();
            rig.lands(database, path, Now::Read);
            // For the write that the test only tells of.
            rig.also_sends("firestore.documents.get");
            rig.settle();
            assert_eq!(rig.sent(), usize::from(is_this), "{database}");
            // Where that is refused, the tab says so.
            rig.lands(database, path, Now::Unread);
            let says = rig.shows(tab).not_refreshed().is_some();
            assert_eq!(says, is_this, "{database}");
        }
    }

    #[test]
    fn that_changed_and_could_not_be_read_is_said_while_its_page_is_on_its_way() {
        covers!("FS-205");
        for (database, says) in [("other", false), ("(default)", true)] {
            let (mut rig, tab) = ada(3);
            rig.load(tab, "0");
            rig.ask(Reading::Tree(tab, TreeDeed::Load(None, node("0/orders"))));
            rig.spawner.run_until_stalled();
            rig.lands(database, "users/ada/orders/o01", Now::Unread);
            assert_eq!(rig.listed_at(tab, "0/orders"), "loading");
            let said = rig.shows(tab).not_refreshed().is_some();
            assert_eq!(said, says, "{database}");
        }
    }

    #[test]
    fn is_as_it_is_by_then_when_it_is_asked_for_again_after_a_stop() {
        covers!("FS-205", "FS-005");
        let created = || Version {
            fields: Default::default(),
            created: None,
            updated: Timestamp::parse_rfc3339("2026-12-22T00:00:00Z").unwrap(),
        };
        // Stopped by itself, and with the node that is closed while everything is expanded.
        for expands in [false, true] {
            let (mut rig, tab) = ada(3);
            rig.load(tab, "0");
            let deed = if expands {
                TreeDeed::ExpandAll(None, node("0/orders"), 100)
            } else {
                TreeDeed::Load(None, node("0/orders"))
            };
            rig.ask(Reading::Tree(tab, deed));
            rig.spawner.run_until_stalled();
            // The page that is on its way has not brought it when it is stopped.
            rig.lands("(default)", "users/ada/orders/o99", Now::Is(created()));
            assert_eq!(rig.listed_at(tab, "0/orders"), "loading");
            let collection = rig.front.firestore.collection_mut(tab).unwrap();
            if expands {
                collection.collapse_all(None, &node("0/orders"));
            } else {
                assert!(collection.stop_below());
            }
            assert_eq!(rig.listed_at(tab, "0/orders"), "not loaded");
            let gone = Now::Gone(Some(created().updated));
            rig.lands("(default)", "users/ada/orders/o99", gone);
            rig.load(tab, "0/orders");
            assert_eq!(rig.listed_at(tab, "0/orders"), "o00 o01 o02");
        }
    }

    #[test]
    fn that_cannot_be_read_stops_an_action_on_everything() {
        covers!("SEC-061");
        let (mut rig, tab) = ada(3);
        rig.load(tab, "0");
        let documents = std::sync::Arc::clone(&rig.network.documents);
        let mut held = documents.lock().unwrap();
        held.put(
            "(default)",
            "users/ada/orders/o01",
            json!({"n": {"laterValue": "x"}}),
        );
        drop(held);
        assert!(rig.shows(tab).why_not_all().is_none());
        rig.load(tab, "0/orders");
        assert_eq!(rig.listed_at(tab, "0/orders"), "o00 o02");
        assert!(rig.shows(tab).why_not_all().is_some());
        // The table shows none of these.
        rig.front.firestore.collection_mut(tab).unwrap().looks.view = DataView::Table;
        assert!(rig.shows(tab).why_not_all().is_none());
    }

    #[test]
    fn goes_with_the_documents_when_they_are_read_again() {
        covers!("FS-012", "FS-005");
        let (mut rig, tab) = ada(3);
        rig.expand(tab, "0", 100);
        rig.read(Reading::Refresh(tab));
        assert_eq!(rig.listed_at(tab, "0"), "not loaded");
        assert!(!rig.is_open(tab, "0"));
        // One that is under way goes with them.
        rig.ask(Reading::Tree(
            tab,
            TreeDeed::ExpandAll(None, node("0"), 100),
        ));
        rig.read(Reading::Refresh(tab));
        assert!(!rig.shows(tab).is_loading_below());
    }

    #[test]
    fn stays_and_is_not_added_to_while_the_connection_cannot_be_read() {
        covers!("LOC-015", "FS-012");
        let (mut rig, tab) = ada(12);
        rig.load(tab, "0");
        rig.load(tab, "0/orders");
        let connection = rig.connection.clone();
        rig.front.connections.lose_one(&connection);
        rig.settle();
        rig.forget();
        rig.told();
        rig.load(tab, "0/orders");
        assert!(rig.told().starts_with("Nothing was done. "));
        rig.expand(tab, "0", 100);
        assert_eq!(rig.sent(), 0);
        assert!(rig.told().starts_with("Nothing was done. "));
        assert!(rig.listed_at(tab, "0/orders").ends_with("o09 more"));
        // What is loaded already is expanded all the same.
        rig.expand(tab, "0/orders", 100);
        assert_eq!(rig.sent(), 0);
    }

    #[test]
    fn has_a_name_column_as_wide_as_it_was_dragged_for_its_pattern() {
        covers!("FS-022");
        let (mut rig, tab) = ada(1);
        rig.read(Reading::OpenInNewTab(rig.root().at("users")));
        let other = rig.front.workspace.focused_tab().unwrap().id();
        assert_eq!(rig.shows(tab).laid().name_width(), None);
        rig.arrange(tab, Arrange::NameWidth(Some(333.0)));
        assert_eq!(rig.shows(tab).laid().name_width(), Some(333.0));
        assert_eq!(
            rig.shows(other).laid().name_width(),
            Some(333.0),
            "of the same pattern"
        );
        let mut rig = rig.started_again();
        let tab = rig.open("users");
        assert_eq!(rig.shows(tab).laid().name_width(), Some(333.0));
        rig.arrange(tab, Arrange::NameWidth(None));
        assert_eq!(rig.shows(tab).laid().name_width(), None);
        let mut rig = rig.started_again();
        let tab = rig.open("users");
        assert_eq!(rig.shows(tab).laid().name_width(), None);
    }

    #[test]
    fn prints_nothing_of_the_users() {
        covers!("SEC-091");
        let mut rig = Rig::new();
        rig.put(&format!("users/a/{SECRET}/{SECRET}"), json!({}));
        rig.put("users/a", json!({SECRET: {"stringValue": SECRET}}));
        let tab = rig.open("users");
        rig.expand(tab, "0", 100);
        let of = node(&format!("0/{SECRET}"));
        for form in [
            format!("{:?}", rig.front.firestore),
            format!("{:?}", rig.shows(tab)),
            format!("{:?}", rig.shows(tab).children()),
            format!(
                "{:?}",
                Reading::Tree(tab, TreeDeed::ExpandAll(None, of.clone(), 1))
            ),
            format!("{:?}", TreeDeed::Load(None, of)),
        ] {
            assert!(!form.contains(SECRET), "{form}");
        }
    }
}
