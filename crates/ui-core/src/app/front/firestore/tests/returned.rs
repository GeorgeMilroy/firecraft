//! A page that comes later than the first is read as the collection was when the first was. What
//! FireCraft itself changed since then stays changed (FS-011, FS-044, FS-205).

#[cfg(test)]
mod a_later_page {
    use std::sync::Arc;
    use std::time::Duration;

    use firecraft_model::firestore::query::{Direction, FieldOperator};
    use firecraft_model::firestore::{DatabaseName, DocumentPath};

    use super::super::*;
    use crate::app::front::firestore::many::Among;
    use crate::app::front::firestore::versions::Version;
    use crate::app::front::firestore::writing::{Answer, Landed, Now, WriteDeed};
    use crate::data_views::editors::Draft;
    use crate::data_views::rows::Mark;
    use crate::status::Status;
    use crate::tokens::data::{REMEMBERED_CHANGE_BYTES, REMEMBERED_CHANGES};

    /// What a row says: its ID, its number and its mark.
    type Shown = (String, Option<Value>, Option<Mark>);

    fn whole(number: &str) -> Draft {
        Draft::Integer(number.to_owned())
    }

    impl Rig {
        fn shown_in(&self, tab: TabId) -> Vec<Shown> {
            let collection = self.front.firestore.collection(tab).unwrap();
            let rows = collection.order().iter();
            let rows = rows.map(|at| collection.rows().get(at).unwrap());
            rows.map(|row| (row.id.clone(), row.fields.get("n").cloned(), row.mark))
                .collect()
        }

        fn adds(&mut self, tab: TabId, id: &str) {
            self.write(WriteDeed::Create(tab, self.root().at("users")));
            self.making().unwrap().set_id(String::from(id));
            self.answer_sheet(Answer::Yes);
            assert!(self.held(&format!("users/{id}")).is_some(), "{id}");
        }

        fn deletes(&mut self, tab: TabId, id: &str) {
            let spot = self.root().at(format!("users/{id}"));
            self.write(WriteDeed::Delete(tab, vec![spot], Among::Picked, 0, None));
            self.agree();
            assert!(self.held(&format!("users/{id}")).is_none(), "{id}");
        }

        fn sets(&mut self, tab: TabId, id: &str, n: &str) {
            let spot = self.root().at(format!("users/{id}"));
            let edit = self.edit(tab, &spot);
            self.types(edit, "n", whole(n));
            self.send(edit);
            let held = self.held(&format!("users/{id}")).unwrap();
            assert_eq!(held["n"], json!({"integerValue": n}), "{id}");
        }

        /// The tab of the document `id`, opened beside the others.
        fn beside(&mut self, id: &str) -> TabId {
            let spot = self.root().at(format!("users/{id}"));
            self.read(Reading::OpenInNewTab(spot));
            self.front.firestore_tab().unwrap().0
        }

        /// Goes `pages` back and as many forward again.
        fn there_and_back(&mut self, tab: TabId, pages: usize) {
            for _ in 0..pages {
                self.read(Reading::PreviousInTab(tab));
            }
            for _ in 0..pages {
                self.read(Reading::MoreInTab(tab));
            }
        }

        fn row_in(&self, tab: TabId, id: &str) -> Option<Shown> {
            self.shown_in(tab).into_iter().find(|row| row.0 == id)
        }
    }

    fn number(row: Option<Shown>) -> Option<Value> {
        row?.1
    }

    /// Fails with the rows that differ alone.
    #[track_caller]
    fn assert_same(now: &[Shown], before: &[Shown]) {
        let only = |these: &[Shown], those: &[Shown]| -> Vec<Shown> {
            let of_these = these.iter().filter(|row| !those.contains(row));
            of_these.cloned().collect()
        };
        let (new, gone) = (only(now, before), only(before, now));
        assert_eq!((new, gone), (Vec::new(), Vec::new()));
        assert!(now == before, "their order or their number is another");
    }

    /// `users` with 120 documents, and a tab with two pages of it.
    fn two_pages() -> (Rig, TabId) {
        let mut rig = Rig::with_users(120);
        let tab = rig.open("users");
        rig.read(Reading::MoreInTab(tab));
        (rig, tab)
    }

    #[test]
    fn a_page_that_was_taken_out_comes_back_with_what_was_changed_since_it_was_read() {
        covers!("FS-205", "FS-044", "FS-011");
        let (mut rig, tab) = two_pages();
        rig.deletes(tab, "u0060");
        rig.sets(tab, "u0061", "7777");
        rig.adds(tab, "u0062-new");
        // Between the last of the first page and the first of the second.
        rig.adds(tab, "u0049-new");
        let before = rig.shown_in(tab);
        assert_eq!(before.len(), 102);
        assert_eq!(rig.row_in(tab, "u0060").unwrap().2, Some(Mark::Deleted));
        assert_eq!(
            number(rig.row_in(tab, "u0061")),
            Some(Value::Integer(7_777))
        );
        rig.forget();
        rig.there_and_back(tab, 1);
        assert_eq!(rig.sent(), 1);
        assert_same(&rig.shown_in(tab), &before);
        // It is of one time still, and what is deleted is no document to anything.
        let collection = rig.front.firestore.collection(tab).unwrap();
        assert!(collection.read_times().unwrap().1.is_none());
        assert_eq!(collection.missing().len(), 1);
        // As often as the user likes.
        rig.there_and_back(tab, 1);
        assert_same(&rig.shown_in(tab), &before);
    }

    #[test]
    fn several_pages_come_back_with_what_was_changed_before_and_after_they_were_taken_out() {
        covers!("FS-205", "FS-044");
        let mut rig = Rig::with_users(170);
        let tab = rig.open("users");
        for _ in 0..2 {
            rig.read(Reading::MoreInTab(tab));
        }
        rig.sets(tab, "u0010", "1010");
        rig.deletes(tab, "u0070");
        rig.adds(tab, "u0120-new");
        let before = rig.shown_in(tab);
        rig.there_and_back(tab, 2);
        assert_same(&rig.shown_in(tab), &before);
        // While they are out, from other tabs.
        for _ in 0..2 {
            rig.read(Reading::PreviousInTab(tab));
        }
        let other = rig.beside("u0080");
        rig.sets(other, "u0080", "8080");
        let other = rig.beside("u0130");
        rig.deletes(other, "u0130");
        rig.adds(tab, "u0099-new");
        for _ in 0..2 {
            rig.read(Reading::MoreInTab(tab));
        }
        let ids = rig.ids(tab);
        let at = ids.iter().position(|id| id == "u0099-new").unwrap();
        assert_eq!((ids.len(), ids[at + 1].as_str()), (152, "u0100"));
        assert_eq!(
            number(rig.row_in(tab, "u0080")),
            Some(Value::Integer(8_080))
        );
        assert_eq!(rig.row_in(tab, "u0130").unwrap().2, Some(Mark::Deleted));
        assert_eq!(rig.row_in(tab, "u0070").unwrap().2, Some(Mark::Deleted));
        assert!(ids.contains(&String::from("u0120-new")));
    }

    #[test]
    fn a_page_that_was_never_there_comes_with_what_was_changed_since_the_first() {
        covers!("FS-205", "FS-011");
        let mut rig = Rig::with_users(120);
        let tab = rig.open("users");
        rig.adds(tab, "u0062-new");
        let other = rig.beside("u0070");
        rig.deletes(other, "u0070");
        assert_eq!(rig.ids(tab).len(), 50, "they are of a later page");
        rig.read(Reading::MoreInTab(tab));
        assert!(rig.row_in(tab, "u0062-new").is_some());
        assert_eq!(rig.row_in(tab, "u0070").unwrap().2, Some(Mark::Deleted));
    }

    #[test]
    fn what_was_undone_comes_back_as_it_is_after_it() {
        covers!("FS-205", "FS-044");
        let (mut rig, tab) = two_pages();
        let untouched = rig.shown_in(tab);
        rig.deletes(tab, "u0060");
        rig.undo_last();
        rig.agree();
        rig.sets(tab, "u0061", "7777");
        rig.undo_last();
        rig.agree();
        assert_same(&rig.shown_in(tab), &untouched);
        rig.there_and_back(tab, 1);
        assert_same(&rig.shown_in(tab), &untouched);
        // What was undone while the page was out.
        rig.deletes(tab, "u0060");
        rig.adds(tab, "u0062-new");
        rig.read(Reading::PreviousInTab(tab));
        rig.undo_last();
        rig.agree();
        assert!(rig.held("users/u0062-new").is_none());
        rig.read(Reading::MoreInTab(tab));
        assert!(rig.row_in(tab, "u0062-new").is_none());
        assert_eq!(rig.row_in(tab, "u0060").unwrap().2, Some(Mark::Deleted));
    }

    #[test]
    fn the_pages_of_a_query_with_a_filter_and_an_order_come_back_the_same() {
        covers!("FS-205", "FS-044");
        let mut rig = Rig::with_users(120);
        let tab = rig.open("users");
        rig.only(
            tab,
            "n",
            crate::app::front::firestore::query::form::Operator::Compares(
                FieldOperator::GreaterThan,
            ),
            whole("5"),
        );
        rig.change(tab, |form| {
            let order = form.add_order();
            form.set_text(order, "n");
            form.set_direction(order, Direction::Descending);
        });
        rig.read(Reading::Run(tab));
        rig.read(Reading::MoreInTab(tab));
        assert_eq!(rig.ids(tab).len(), 100);
        // One that the query finds no more, one that it would find elsewhere, and one that is gone.
        rig.sets(tab, "u0070", "1");
        rig.sets(tab, "u0071", "7777");
        rig.deletes(tab, "u0072");
        // Whether a query finds a new one is the server's to say.
        rig.adds(tab, "u0073-new");
        let before = rig.shown_in(tab);
        assert_eq!(rig.row_in(tab, "u0070").unwrap().2, Some(Mark::Unmatched));
        rig.there_and_back(tab, 1);
        assert_same(&rig.shown_in(tab), &before);
    }

    #[test]
    fn a_refresh_reads_what_there_is_and_keeps_nothing_of_the_changes_before_it() {
        covers!("FS-205", "FS-012");
        let (mut rig, tab) = two_pages();
        rig.deletes(tab, "u0060");
        rig.adds(tab, "u0062-new");
        // One that did not succeed leaves everything as it was, the changes included.
        rig.mood(Mood::Refuses);
        rig.read(Reading::Refresh(tab));
        rig.mood(Mood::Answers);
        let before = rig.shown_in(tab);
        rig.there_and_back(tab, 1);
        assert_same(&rig.shown_in(tab), &before);
        rig.read(Reading::Refresh(tab));
        let collection = rig.front.firestore.collection(tab).unwrap();
        assert_eq!(collection.changes_kept(), 0);
        assert!(rig.row_in(tab, "u0060").is_none());
        // Somebody else's change is seen after a refresh, and not undone by what was known before.
        rig.network
            .documents
            .lock()
            .unwrap()
            .remove("(default)", "users/u0062-new");
        rig.read(Reading::Refresh(tab));
        rig.there_and_back(tab, 1);
        assert!(rig.row_in(tab, "u0062-new").is_none());
    }

    #[test]
    fn after_more_changes_than_are_kept_the_next_page_is_read_now_and_both_times_are_said() {
        covers!("FS-205", "FS-011");
        let (mut rig, tab) = two_pages();
        rig.deletes(tab, "u0060");
        rig.sets(tab, "u0061", "7777");
        rig.adds(tab, "u0062-new");
        let updated = {
            let documents = rig.network.documents.lock().unwrap();
            documents.update_time("(default)", "users/u0061").unwrap()
        };
        let version = Arc::new(Version {
            fields: Default::default(),
            created: None,
            updated: firecraft_model::firestore::Timestamp::parse_rfc3339(&updated).unwrap(),
        });
        let root = rig.root();
        let collection = rig.front.firestore.collection_mut(tab).unwrap();
        let mut most = 0;
        for at in 0..REMEMBERED_CHANGES {
            let path = format!("users/z{at:05}");
            let spot = root.at(&path);
            let path = DocumentPath::from_text(&path).unwrap();
            collection.landed(&spot, &path, Some(&version), None);
            most = most.max(collection.changes_kept());
        }
        assert!(most <= REMEMBERED_CHANGES, "{most}");
        assert_eq!(collection.changes_kept(), 0);
        // Nothing that is shown was read at another time yet.
        assert!(collection.read_times().unwrap().1.is_none());
        rig.there_and_back(tab, 1);
        let collection = rig.front.firestore.collection(tab).unwrap();
        let (last, first) = collection.read_times().unwrap();
        assert_ne!(Some(last), first);
        assert!(first.is_some());
        assert!(rig.row_in(tab, "u0060").is_none());
        assert!(rig.row_in(tab, "u0062-new").is_some());
        assert_eq!(
            number(rig.row_in(tab, "u0061")),
            Some(Value::Integer(7_777))
        );
        // Without the page, it is of one time again.
        rig.read(Reading::PreviousInTab(tab));
        let collection = rig.front.firestore.collection(tab).unwrap();
        assert!(collection.read_times().unwrap().1.is_none());
    }

    #[test]
    fn what_was_created_in_a_page_that_broke_off_stands_in_its_place_once_the_page_is_whole() {
        covers!("FS-205", "FS-044");
        let mut rig = Rig::with_users(120);
        let tab = rig.open("users");
        rig.mood(Mood::Breaks(10));
        rig.read(Reading::MoreInTab(tab));
        rig.mood(Mood::Answers);
        assert_eq!(rig.ids(tab).len(), 60);
        rig.adds(tab, "u0055-new");
        let place = |rig: &Rig| rig.ids(tab).iter().position(|id| id == "u0055-new");
        assert_eq!(place(&rig), Some(56));
        rig.read(Reading::MoreInTab(tab));
        let mut sorted = rig.ids(tab);
        sorted.sort();
        assert_eq!((place(&rig), rig.ids(tab)), (Some(56), sorted));
    }

    #[test]
    fn what_was_created_in_a_stopped_page_that_is_read_now_comes_once() {
        covers!("FS-205", "FS-011");
        let mut rig = Rig::with_users(450);
        rig.set("behavior.firestore_page_size", 200);
        rig.settle();
        let tab = rig.open("users");
        assert_eq!(rig.ids(tab).len(), 200);
        rig.sets(tab, "u0000", "7777");
        let updated = {
            let documents = rig.network.documents.lock().unwrap();
            documents.update_time("(default)", "users/u0000").unwrap()
        };
        let version = Arc::new(Version {
            fields: Default::default(),
            created: None,
            updated: firecraft_model::firestore::Timestamp::parse_rfc3339(&updated).unwrap(),
        });
        let root = rig.root();
        let collection = rig.front.firestore.collection_mut(tab).unwrap();
        for at in 0..=REMEMBERED_CHANGES {
            let path = format!("users/z{at:05}");
            let spot = root.at(&path);
            let path = DocumentPath::from_text(&path).unwrap();
            collection.landed(&spot, &path, Some(&version), None);
        }
        assert_eq!(collection.changes_kept(), 0);
        // More of the next page is there than is taken in at once when it is stopped.
        rig.ask(Reading::MoreInTab(tab));
        rig.spawner.run_until_stalled();
        rig.front.follow();
        // One that is created while the page arrives stands in its place.
        let path = DocumentPath::from_text("users/u0205-new").unwrap();
        let collection = rig.front.firestore.collection_mut(tab).unwrap();
        assert!(collection.is_loading());
        collection.landed(&root.at("users/u0205-new"), &path, Some(&version), None);
        let ids = rig.ids(tab);
        assert!(ids.is_sorted() && ids.contains(&String::from("u0205-new")));
        rig.read(Reading::Stop(tab));
        let there = rig.ids(tab).len();
        assert!(there > 230 && there < 400, "{there}");
        rig.adds(tab, "u0210-new");
        assert!(rig.ids(tab).is_sorted());
        rig.read(Reading::MoreInTab(tab));
        let mut ids = rig.ids(tab);
        assert_eq!(ids.iter().filter(|id| *id == "u0210-new").count(), 1);
        assert!(ids.is_sorted());
        assert_eq!(ids.len(), 400);
        ids.dedup();
        assert_eq!(ids.len(), 400);
    }

    #[test]
    fn once_a_page_was_read_an_hour_after_the_first_nothing_older_is_put_among_its_rows() {
        covers!("FS-205", "FS-011");
        let mut rig = Rig::with_users(170);
        let tab = rig.open("users");
        rig.adds(tab, "u0062-new");
        // Another client deletes it, and changes something after that.
        let documents = || rig.network.documents.lock().unwrap();
        documents().remove("(default)", "users/u0062-new");
        rig.other_writes("users/u0000", json!({}));
        // The clock of this device is a year before the server's here.
        rig.clock.advance(Duration::from_hours(24 * 400));
        for _ in 0..2 {
            rig.read(Reading::MoreInTab(tab));
            let collection = rig.front.firestore.collection(tab).unwrap();
            assert!(collection.read_times().unwrap().1.is_some());
            assert!(rig.row_in(tab, "u0062-new").is_none());
        }
        assert_eq!(rig.ids(tab).len(), 150);
    }

    /// Saves `n` of u0061 while its page is out. The answer of the save is lost, and another client
    /// adds a field right after it, so that what the document is now must be read: as the last of
    /// the requests that are `answered`, or in vain when it is one more.
    fn saved_while_out(answered: Option<usize>) -> (Rig, TabId) {
        let (mut rig, tab) = two_pages();
        let edit = rig.edit(tab, &rig.root().at("users/u0061"));
        rig.types(edit, "n", whole("7777"));
        rig.read(Reading::PreviousInTab(tab));
        let theirs = json!({"n": {"integerValue": "7777"}, "more": {"booleanValue": true}});
        *rig.network.lost.lock().unwrap() = Some(true);
        *rig.network.between.lock().unwrap() = Some((String::from("users/u0061"), theirs));
        if let Some(answered) = answered {
            rig.refuse_after(answered);
        }
        rig.send(edit);
        rig.wait();
        assert_eq!(
            rig.held("users/u0061").unwrap()["n"]["integerValue"],
            "7777"
        );
        (rig, tab)
    }

    #[test]
    fn a_change_whose_outcome_had_to_be_read_is_on_the_page_that_was_out() {
        covers!("FS-205", "FS-044");
        let (mut rig, tab) = saved_while_out(None);
        rig.read(Reading::MoreInTab(tab));
        assert_eq!(
            number(rig.row_in(tab, "u0061")),
            Some(Value::Integer(7_777))
        );
        let collection = rig.front.firestore.collection(tab).unwrap();
        let mut rows = collection.rows().iter();
        let row = rows.find(|row| row.id == "u0061").unwrap();
        assert!(
            row.fields.get("more").is_some(),
            "as the other client left it"
        );
        assert!(collection.read_times().unwrap().1.is_none());
    }

    #[test]
    fn a_change_whose_outcome_could_not_be_read_has_the_next_page_read_now() {
        covers!("FS-205", "FS-011");
        // The save, sent again, and the look at what became of it are answered.
        let (mut rig, tab) = saved_while_out(Some(3));
        let warned = rig.news();
        assert!(warned.iter().any(|it| it.status == Status::Warning));
        rig.answer_all();
        rig.read(Reading::MoreInTab(tab));
        assert_eq!(
            number(rig.row_in(tab, "u0061")),
            Some(Value::Integer(7_777))
        );
        let collection = rig.front.firestore.collection(tab).unwrap();
        assert!(collection.read_times().unwrap().1.is_some());
    }

    #[test]
    fn that_is_shown_says_so_when_a_change_of_it_could_not_be_read() {
        covers!("FS-205", "FS-012");
        let (mut rig, tab) = two_pages();
        let marked = |rig: &Rig| {
            let halted = rig.front.firestore.collection(tab).unwrap().not_refreshed();
            halted.is_some_and(|it| it.report.message.contains("could not be read again"))
        };
        // Reading what became of it is refused, once while nothing else is read and once while the
        // refresh that does not have it yet is on its way.
        for refreshes in [false, true] {
            assert!(!marked(&rig));
            if refreshes {
                rig.ask(Reading::Refresh(tab));
                rig.spawner.run_until_stalled();
            }
            rig.other_writes("users/u0001", json!({"n": {"integerValue": "7777"}}));
            let spot = rig.root().at("users/u0001");
            let landed = Landed {
                to: rig.front.firestore.leads[&spot.connection].clone(),
                this: DatabaseName::new("demo-project", "(default)").unwrap(),
                path: DocumentPath::from_text("users/u0001").unwrap(),
                spot,
                now: Now::Unread,
            };
            rig.front.firestore.land(landed);
            assert!(marked(&rig), "{refreshes}");
            rig.settle();
            assert!(marked(&rig), "{refreshes}");
            rig.read(Reading::MoreInTab(tab));
            assert!(marked(&rig), "its row is the same");
            let printed = format!("{:?}", rig.front.firestore);
            assert!(!printed.contains("u0001"));
            rig.read(Reading::Refresh(tab));
            assert!(!marked(&rig));
            assert_eq!(
                number(rig.row_in(tab, "u0001")),
                Some(Value::Integer(7_777))
            );
        }
        // One that nothing shows leaves the view as it is.
        rig.adds(tab, "u0062-new");
        rig.sets(tab, "u0002", "5");
        assert!(!marked(&rig));
    }

    #[test]
    fn the_count_beside_the_rows_is_of_the_time_of_the_pages_that_follow() {
        covers!("FS-011", "FS-010");
        let (mut rig, tab) = two_pages();
        let first = {
            let collection = rig.front.firestore.collection(tab).unwrap();
            collection.read_times().unwrap().0.to_owned()
        };
        rig.adds(tab, "u0062-new");
        let version = Arc::new(Version {
            fields: Default::default(),
            created: None,
            updated: firecraft_model::firestore::Timestamp::parse_rfc3339(&first).unwrap(),
        });
        let root = rig.root();
        rig.read(Reading::CountShown(tab));
        for at in 0..REMEMBERED_CHANGES {
            let path = format!("users/z{at:05}");
            let spot = root.at(&path);
            let path = DocumentPath::from_text(&path).unwrap();
            let collection = rig.front.firestore.collection_mut(tab).unwrap();
            collection.landed(&spot, &path, Some(&version), None);
        }
        rig.read(Reading::CountShown(tab));
        assert_eq!(rig.collection(tab).totals().counted(), Some("121"));
        // The same when one that was refused is taken again.
        rig.mood(Mood::Invalid);
        rig.read(Reading::CountShown(tab));
        rig.mood(Mood::Answers);
        rig.read(Reading::CalculateAgain(tab));
        assert_eq!(rig.collection(tab).totals().counted(), Some("121"));
        let asked = rig.network.counted_at.lock().unwrap().clone();
        let times = [Some(first), None, None, None];
        assert_eq!(asked, times);
    }

    #[test]
    fn after_larger_changes_than_are_kept_the_next_page_is_read_now_and_both_times_are_said() {
        covers!("FS-205", "FS-011");
        let (mut rig, tab) = two_pages();
        rig.deletes(tab, "u0060");
        rig.sets(tab, "u0061", "7777");
        let updated = {
            let documents = rig.network.documents.lock().unwrap();
            documents.update_time("(default)", "users/u0061").unwrap()
        };
        let size = 1_000_000;
        let version = Arc::new(Version {
            fields: [(String::from("t"), Value::String("x".repeat(size)))]
                .into_iter()
                .collect(),
            created: None,
            updated: firecraft_model::firestore::Timestamp::parse_rfc3339(&updated).unwrap(),
        });
        let root = rig.root();
        let collection = rig.front.firestore.collection_mut(tab).unwrap();
        // The same document again and again is remembered once.
        let fit = REMEMBERED_CHANGE_BYTES / size;
        for at in (0..fit).chain([0; 20]) {
            let path = format!("users/z{at}");
            let spot = root.at(&path);
            let path = DocumentPath::from_text(&path).unwrap();
            collection.landed(&spot, &path, Some(&version), None);
        }
        assert_eq!(collection.changes_kept(), fit + 2);
        // One more is too much, though they are few.
        let path = DocumentPath::from_text("users/zz").unwrap();
        collection.landed(&root.at("users/zz"), &path, Some(&version), None);
        assert_eq!(collection.changes_kept(), 0);
        rig.there_and_back(tab, 1);
        let collection = rig.front.firestore.collection(tab).unwrap();
        let (last, first) = collection.read_times().unwrap();
        assert!(first.is_some_and(|first| first != last));
        assert!(rig.row_in(tab, "u0060").is_none());
        assert_eq!(
            number(rig.row_in(tab, "u0061")),
            Some(Value::Integer(7_777))
        );
    }
}
