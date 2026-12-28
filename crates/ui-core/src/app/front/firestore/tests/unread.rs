//! Documents that cannot be read: their number stays beside the rows, and nothing is done with
//! everything while it leaves them out (SEC-061).

#[cfg(test)]
mod counted {
    use firecraft_model::firestore::query::FieldOperator;
    use firecraft_model::{Category, Error, error_code};
    use firecraft_testkit::covers;
    use serde_json::json;

    use super::super::{Mood, Reading, Rig, SECRET, Why};
    use crate::app::front::firestore::collection::DataView;
    use crate::app::front::firestore::halted::Halted;
    use crate::app::front::firestore::query::form::{Form, Operator};
    use crate::app::front::firestore::spot::Spot;
    use crate::app::front::firestore::words::{Sought, refusal};
    use crate::app::front::firestore::writing::{Answer, Sheet, WriteDeed};
    use crate::app::workspace::model::TabId;
    use crate::data_views::editors::Draft;
    use crate::data_views::rows::More;
    use crate::status::Status;

    /// A rig with `count` users, of which those at `unread` hold a value of an unknown type.
    fn with_unread(count: usize, unread: &[usize]) -> Rig {
        let rig = Rig::with_users(count);
        for at in unread {
            rig.put(
                &format!("users/u{at:04}"),
                json!({SECRET: {"laterValue": SECRET}}),
            );
        }
        rig
    }

    /// Whether the user `id` is there.
    fn is_there(rig: &Rig, id: &str) -> bool {
        let documents = rig.network.documents.lock().unwrap();
        documents
            .fields("(default)", &format!("users/{id}"))
            .is_some()
    }

    fn yes(rig: &Rig) -> Reading {
        let sheet = rig.front.firestore.writing.sheet();
        let number = sheet.expect("nothing is asked").number();
        Reading::Write(WriteDeed::Answer(number, Answer::Yes))
    }

    /// Nothing is asked any more, nothing was sent, and the last notice says why.
    fn is_refused(rig: &mut Rig) {
        assert!(rig.front.firestore.writing.sheet().is_none());
        let news = rig.front.firestore.writing.take_news();
        let said = news.last().expect("nothing is said");
        assert_eq!(said.status, Status::Warning);
        let why = "1 document of this result cannot be read here";
        assert!(said.text.starts_with(why), "{}", said.text);
        assert!(is_there(rig, "u0000") && is_there(rig, "u0001"));
    }

    /// A first page of fifty that were all read and selected at once, with one on the next page
    /// that cannot be read.
    fn all_of_the_first_page() -> (Rig, TabId) {
        let mut rig = with_unread(60, &[55]);
        let tab = rig.open("users");
        assert_eq!(rig.collection(tab).unread(), 0);
        rig.collection(tab).select_as(0..50, Some(0), true);
        (rig, tab)
    }

    /// What a menu that is opened now offers for the selected documents.
    fn delete(rig: &Rig, tab: TabId) -> WriteDeed {
        let collection = rig.front.firestore.collection(tab).unwrap();
        let rows = collection
            .selected()
            .iter()
            .map(|at| &**collection.rows().get(*at).unwrap());
        let spots = rows.map(|row| rig.root().at(format!("users/{}", row.id)));
        let spots: Vec<Spot> = spots.collect();
        let among = collection.among(&spots);
        WriteDeed::Delete(tab, spots, among, 0, None)
    }

    #[test]
    fn their_number_is_said_beside_the_rows_and_nothing_else_of_them() {
        covers!("SEC-061", "SEC-091");
        let mut rig = with_unread(60, &[3, 55]);
        let tab = rig.open("users");
        let collection = rig.collection(tab);
        assert_eq!(
            collection.unread_notice().unwrap(),
            "1 document of this result is not shown: it holds something that this version of \
             FireCraft cannot read."
        );
        assert_eq!(
            collection.count(),
            "49 of 50 loaded documents shown, more may exist"
        );
        rig.read(Reading::MoreInTab(tab));
        let collection = rig.collection(tab);
        assert_eq!(collection.count(), "58 of 60 documents shown, all loaded");
        let notice = collection.unread_notice().unwrap();
        assert!(notice.starts_with("2 documents of this result are not shown"));
        assert!(collection.unread_beside().unwrap().contains("2 documents"));
        let why = collection.why_not_all().unwrap();
        for text in [notice, why, format!("{collection:?}")] {
            for held in [SECRET, "laterValue", "u0003", "u0055"] {
                assert!(!text.contains(held), "{text}");
            }
        }
    }

    #[test]
    fn a_result_that_was_read_whole_says_nothing_of_them() {
        covers!("SEC-061");
        let mut rig = with_unread(4, &[]);
        let tab = rig.open("users");
        let collection = rig.collection(tab);
        assert!(collection.unread_notice().is_none() && collection.unread_beside().is_none());
        collection.select_as(0..4, Some(0), true);
        assert!(collection.is_all_selected() && collection.why_not_selected().is_none());
        assert_eq!(collection.count(), "4 documents, all loaded");
    }

    #[test]
    fn they_are_counted_as_they_arrive_and_anew_when_the_page_is_read_again() {
        covers!("FS-052");
        let mut rig = with_unread(4, &[1]);
        let tab = rig.open("users");
        rig.read(Reading::Run(tab));
        assert_eq!(rig.collection(tab).unread(), 1);

        // What came before a stop is shown with its number.
        rig.ask(Reading::Run(tab));
        let collection = rig.collection(tab);
        collection.take_part(r#"{"unread":1}"#);
        collection.show_arrived();
        assert_eq!((collection.rows().len(), collection.unread()), (0, 1));
        collection.take_part(r#"{"unread":1}"#);
        collection.show_arrived();
        collection.stop();
        assert_eq!((collection.rows().len(), collection.unread()), (0, 2));
        assert!(collection.why_not_all().is_some());
        rig.read(Reading::Again(tab));
        let collection = rig.collection(tab);
        assert_eq!((collection.rows().len(), collection.unread()), (3, 1));
        assert_eq!(rig.why(tab), None);

        // A stream that breaks off keeps the number of what came.
        rig.mood(Mood::Breaks(3));
        rig.read(Reading::Run(tab));
        let collection = rig.collection(tab);
        assert_eq!((collection.rows().len(), collection.unread()), (2, 1));
    }

    #[test]
    fn a_page_after_which_the_next_is_not_known_is_shown_and_read_again_from_the_first() {
        covers!("FS-044");
        let mut rig = with_unread(60, &[]);
        let tab = rig.open("users");
        // The last document of the page has no value that can be read in the field of the order.
        let message = |at: usize| {
            let value = if at == 49 {
                "laterValue"
            } else {
                "integerValue"
            };
            json!({"document": {
                "name": format!("projects/demo-project/databases/(default)/documents/users/u{at:04}"),
                "fields": {"n": {value: "1"}},
                "createTime": "2026-12-01T08:30:00Z", "updateTime": "2026-12-01T08:30:00Z",
            }, "readTime": "2026-12-19T00:00:00Z"})
        };
        let page: Vec<_> = (0..50).map(message).collect();
        rig.change(tab, |form| {
            let order = form.add_order();
            form.set_text(order, "n");
        });
        *rig.network.instead.lock().unwrap() = Some(json!(page).to_string());
        rig.read(Reading::Run(tab));
        assert_eq!(rig.why(tab), Some(Why::Refused));
        let collection = rig.collection(tab);
        assert_eq!((collection.rows().len(), collection.unread()), (49, 1));
        assert!(!collection.has_next());
        assert_ne!(collection.more_rows(), More::None);
        let report = &collection.halted().unwrap().report;
        assert!(report.next_step.contains("where the next page begins"));

        *rig.network.instead.lock().unwrap() = None;
        rig.read(Reading::Again(tab));
        assert_eq!((rig.ids(tab).len(), rig.why(tab)), (50, None));
        assert_eq!(rig.collection(tab).unread(), 0);
    }

    #[test]
    fn everything_is_not_deleted_while_it_leaves_them_out_and_picked_rows_are() {
        covers!("SEC-061");
        let mut rig = with_unread(5, &[2]);
        let tab = rig.open("users");
        rig.collection(tab).select_as(0..4, Some(0), true);
        let all = delete(&rig, tab);
        rig.read(Reading::Write(all));
        is_refused(&mut rig);

        // The same rows picked as a range, and one of them alone.
        rig.collection(tab).select(0..4, Some(0));
        let picked = delete(&rig, tab);
        rig.read(Reading::Write(picked));
        assert!(matches!(
            rig.front.firestore.writing.sheet(),
            Some(Sheet::Question(_))
        ));
        let agreed = yes(&rig);
        rig.read(agreed);
        assert!(rig.there(tab).is_empty(), "{:?}", rig.there(tab));
        assert!(!is_there(&rig, "u0000") && !is_there(&rig, "u0004"));
        assert!(is_there(&rig, "u0002"), "the one that cannot be read");
    }

    #[test]
    fn a_deletion_of_everything_is_judged_again_when_its_question_is_answered() {
        covers!("SEC-061");
        let (mut rig, tab) = all_of_the_first_page();
        let all = delete(&rig, tab);
        rig.read(Reading::Write(all));
        // The next page comes while the question is open.
        rig.read(Reading::MoreInTab(tab));
        assert_eq!(rig.collection(tab).unread(), 1);
        let agreed = yes(&rig);
        rig.read(agreed);
        is_refused(&mut rig);

        // What was picked was shown and is deleted, whatever comes meanwhile.
        let (mut rig, tab) = all_of_the_first_page();
        rig.collection(tab).select(0..2, Some(0));
        let picked = delete(&rig, tab);
        rig.read(Reading::Write(picked));
        rig.read(Reading::MoreInTab(tab));
        let agreed = yes(&rig);
        rig.read(agreed);
        assert!(!is_there(&rig, "u0000") && !is_there(&rig, "u0001"));
    }

    #[test]
    fn a_deletion_of_everything_stays_refused_when_its_tab_shows_it_no_more() {
        covers!("SEC-061");
        for closes in [true, false] {
            let (mut rig, tab) = all_of_the_first_page();
            let all = delete(&rig, tab);
            rig.read(Reading::Write(all));
            rig.read(Reading::MoreInTab(tab));
            if closes {
                rig.front.workspace.close(tab, String::from("users"));
            } else {
                let other = rig.root().at("teams");
                rig.read(Reading::Open(other));
            }
            rig.settle();
            assert!(
                rig.front
                    .firestore
                    .collection(tab)
                    .is_none_or(|it| it.unread() == 0)
            );
            let agreed = yes(&rig);
            rig.read(agreed);
            is_refused(&mut rig);
        }
    }

    #[test]
    fn a_deletion_of_everything_stays_refused_when_its_tab_comes_back_to_it() {
        covers!("SEC-061");
        let (mut rig, tab) = all_of_the_first_page();
        let all = delete(&rig, tab);
        rig.read(Reading::Write(all));
        rig.read(Reading::MoreInTab(tab));
        assert_eq!(rig.collection(tab).unread(), 1);
        for path in ["teams", "users"] {
            let there = rig.root().at(path);
            rig.read(Reading::Open(there));
        }
        // The first page alone holds nothing that cannot be read.
        assert_eq!(rig.collection(tab).unread(), 0);
        let agreed = yes(&rig);
        rig.read(agreed);
        is_refused(&mut rig);
        // Asked anew it is another question, about what is there now.
        rig.collection(tab).select_as(0..50, Some(0), true);
        let all = delete(&rig, tab);
        rig.read(Reading::Write(all));
        assert!(rig.front.firestore.writing.sheet().is_some());
    }

    #[test]
    fn the_last_page_is_taken_out_from_memory_with_what_was_said_of_it() {
        covers!("FS-044", "SEC-061");
        let mut rig = with_unread(120, &[3, 55]);
        let tab = rig.open("users");
        assert!(!rig.collection(tab).has_previous());
        let said = |rig: &mut Rig| {
            let collection = rig.collection(tab);
            let shown = (collection.count(), collection.unread());
            (shown, collection.is_whole(), rig.ids(tab))
        };
        let mut pages = vec![said(&mut rig)];
        for _ in 0..2 {
            rig.read(Reading::MoreInTab(tab));
            pages.push(said(&mut rig));
        }
        assert_eq!(
            pages[2].0,
            ("118 of 120 documents shown, all loaded".to_owned(), 2)
        );
        rig.collection(tab).select([0, 97, 110], Some(110));
        rig.forget();
        rig.read(Reading::PreviousInTab(tab));
        assert_eq!(said(&mut rig), pages[1]);
        let collection = rig.collection(tab);
        assert_eq!(collection.selected().iter().collect::<Vec<_>>(), [&0, &97]);
        assert!(collection.current().is_none());
        rig.read(Reading::PreviousInTab(tab));
        assert_eq!(said(&mut rig), pages[0]);
        assert!(!rig.collection(tab).has_previous());
        rig.read(Reading::PreviousInTab(tab));
        assert_eq!(said(&mut rig), pages[0]);
        assert_eq!(rig.sent(), 0);

        // The page is read again, and nothing else.
        rig.read(Reading::MoreInTab(tab));
        assert_eq!((rig.sent(), said(&mut rig)), (1, pages[1].clone()));
    }

    #[test]
    fn a_page_that_arrived_is_taken_in_before_an_answer_is_judged() {
        covers!("SEC-061");
        let (mut rig, tab) = all_of_the_first_page();
        let all = delete(&rig, tab);
        rig.read(Reading::Write(all));
        let agreed = yes(&rig);
        rig.ask(Reading::MoreInTab(tab));
        rig.spawner.run_until_stalled();
        assert_eq!(rig.collection(tab).unread(), 0, "nothing looked at it yet");
        rig.ask(agreed);
        rig.settle();
        is_refused(&mut rig);
    }

    #[test]
    fn nothing_is_asked_about_everything_once_documents_came_that_cannot_be_read() {
        covers!("SEC-061");
        // Before the first question.
        let (mut rig, tab) = all_of_the_first_page();
        let all = delete(&rig, tab);
        rig.ask(Reading::MoreInTab(tab));
        rig.ask(Reading::Write(all));
        rig.settle();
        assert_eq!(rig.collection(tab).unread(), 1);
        is_refused(&mut rig);

        // Before the one about a document that others changed.
        let (mut rig, tab) = all_of_the_first_page();
        let all = delete(&rig, tab);
        rig.read(Reading::Write(all));
        let changed = json!({"n": {"integerValue": "7"}});
        rig.network
            .documents
            .lock()
            .unwrap()
            .change("(default)", "users/u0001", changed);
        let agreed = yes(&rig);
        rig.ask(Reading::MoreInTab(tab));
        rig.ask(agreed);
        rig.settle();
        assert_eq!(rig.collection(tab).unread(), 1);
        is_refused(&mut rig);
    }

    /// Has the first page read again, after which nothing is selected.
    fn refresh(rig: &mut Rig, tab: TabId, unread: u64) {
        rig.read(Reading::Refresh(tab));
        let collection = rig.collection(tab);
        assert!(collection.selected().is_empty());
        assert_eq!(collection.unread(), unread);
    }

    #[test]
    fn an_offer_to_delete_everything_is_judged_by_what_a_refresh_brought() {
        covers!("SEC-061");
        // The menu was open while the refresh brought one.
        let (mut rig, tab) = all_of_the_first_page();
        let all = delete(&rig, tab);
        rig.put("users/u0003a", json!({SECRET: {"laterValue": SECRET}}));
        refresh(&mut rig, tab, 1);
        rig.read(Reading::Write(all));
        is_refused(&mut rig);

        // The first refresh brought none, and what is asked then is about everything all the same.
        let (mut rig, tab) = all_of_the_first_page();
        let all = delete(&rig, tab);
        refresh(&mut rig, tab, 0);
        rig.read(Reading::Write(all));
        assert!(rig.front.firestore.writing.sheet().is_some());
        rig.put("users/u0003a", json!({SECRET: {"laterValue": SECRET}}));
        refresh(&mut rig, tab, 1);
        let agreed = yes(&rig);
        rig.read(agreed);
        is_refused(&mut rig);

        // Rows that were picked are deleted, whatever a refresh brought.
        let (mut rig, tab) = all_of_the_first_page();
        rig.collection(tab).select(0..2, Some(0));
        let picked = delete(&rig, tab);
        rig.put("users/u0003a", json!({SECRET: {"laterValue": SECRET}}));
        refresh(&mut rig, tab, 1);
        rig.read(Reading::Write(picked));
        let agreed = yes(&rig);
        rig.read(agreed);
        assert!(!is_there(&rig, "u0000") && !is_there(&rig, "u0001"));
        assert!(is_there(&rig, "u0002"));
    }

    #[test]
    fn a_refresh_that_arrived_is_taken_in_before_an_offer_is_judged() {
        covers!("SEC-061");
        let (mut rig, tab) = all_of_the_first_page();
        let all = delete(&rig, tab);
        rig.put("users/u0003a", json!({SECRET: {"laterValue": SECRET}}));
        rig.ask(Reading::Refresh(tab));
        rig.spawner.run_until_stalled();
        assert_eq!(rig.collection(tab).unread(), 0, "nothing looked at it yet");
        rig.ask(Reading::Write(all));
        // It is said at once, before anything is asked of the engine.
        is_refused(&mut rig);
    }

    #[test]
    fn an_offer_for_documents_that_are_not_all_shown_any_more_does_nothing_and_says_so() {
        covers!("SEC-061");
        for all in [false, true] {
            let mut rig = with_unread(5, &[]);
            let tab = rig.open("users");
            rig.collection(tab).select_as(0..5, Some(0), all);
            let offer = delete(&rig, tab);
            rig.network
                .documents
                .lock()
                .unwrap()
                .remove("(default)", "users/u0003");
            refresh(&mut rig, tab, 0);
            rig.read(Reading::Write(offer));
            assert!(rig.front.firestore.writing.sheet().is_none());
            let news = rig.front.firestore.writing.take_news();
            assert!(news[0].text.contains("so nothing was done"), "{all}");
            assert!(is_there(&rig, "u0000") && is_there(&rig, "u0004"));
        }

        // The tab shows another collection by now, so that nothing says what everything is.
        let (mut rig, tab) = all_of_the_first_page();
        let offer = delete(&rig, tab);
        let other = rig.root().at("teams");
        rig.read(Reading::Open(other));
        rig.front.firestore.writing.take_news();
        rig.read(Reading::Write(offer));
        assert!(rig.front.firestore.writing.sheet().is_none());
        let news = rig.front.firestore.writing.take_news();
        assert!(news[0].text.contains("so nothing was done"));

        // Or it is closed.
        let (mut rig, tab) = all_of_the_first_page();
        let offer = delete(&rig, tab);
        rig.front.workspace.close(tab, String::from("users"));
        rig.settle();
        rig.read(Reading::Write(offer));
        assert!(rig.front.firestore.writing.sheet().is_none());
        let news = rig.front.firestore.writing.take_news();
        assert!(news[0].text.contains("so nothing was done"));
    }

    #[test]
    fn one_document_that_changed_is_not_deleted_as_everything_any_more() {
        covers!("SEC-061");
        let mut rig = with_unread(1, &[]);
        let tab = rig.open("users");
        rig.collection(tab).select_as(0..1, Some(0), true);
        let all = delete(&rig, tab);
        rig.read(Reading::Write(all));
        {
            let mut documents = rig.network.documents.lock().unwrap();
            let changed = json!({"n": {"integerValue": "7"}});
            documents.change("(default)", "users/u0000", changed);
        }
        let agreed = yes(&rig);
        rig.read(agreed);
        // Both versions are shown, and the newer one could be deleted.
        assert!(matches!(
            rig.front.firestore.writing.sheet(),
            Some(Sheet::Differs(_))
        ));
        rig.put("users/u0001", json!({SECRET: {"laterValue": SECRET}}));
        rig.read(Reading::Refresh(tab));
        assert_eq!(rig.collection(tab).unread(), 1);
        let agreed = yes(&rig);
        rig.read(agreed);
        is_refused(&mut rig);
    }

    #[test]
    fn a_document_that_cannot_be_read_is_not_opened_and_says_what_stands_in_the_way() {
        covers!("SEC-061");
        let mut rig = with_unread(2, &[1]);
        let tab = rig.open("users/u0001");
        let document = rig.front.firestore.document(tab).unwrap();
        assert!(document.row().is_none());
        let next = &document.halted().unwrap().report.next_step;
        assert!(
            next.contains("a value of a kind it does not know"),
            "{next}"
        );
        assert!(!next.contains(SECRET), "{next}");
    }

    #[test]
    fn one_row_selected_all_at_once_is_everything_too() {
        covers!("SEC-061");
        let mut rig = with_unread(2, &[1]);
        let tab = rig.open("users");
        rig.collection(tab).select_as(0..1, Some(0), true);
        let all = delete(&rig, tab);
        rig.read(Reading::Write(all));
        assert!(rig.front.firestore.writing.sheet().is_none());
        assert_eq!(rig.front.firestore.writing.take_news().len(), 1);
        // The one document that is pointed at in the tree was picked.
        rig.collection(tab).looks.view = DataView::Tree;
        let one = delete(&rig, tab);
        rig.read(Reading::Write(one));
        assert!(rig.front.firestore.writing.sheet().is_some());
    }

    #[test]
    fn a_page_that_is_refused_says_why_and_is_read_again() {
        covers!("SEC-061", "FS-009");
        for other in [Some("others/u0070"), None] {
            let mut rig = Rig::with_users(120);
            {
                let mut documents = rig.network.documents.lock().unwrap();
                documents.misname("(default)", "users/u0070", other);
            }
            let users = rig.root().at("users");
            let tab = rig.open("users");
            rig.read(Reading::Toggle(users.clone()));
            rig.read(Reading::MoreInTab(tab));
            rig.read(Reading::More(users.clone(), None));
            // A query shows what came before it, and a listing is refused whole; both say why.
            let says_why = |halted: Option<&Halted>| {
                let halted = halted.unwrap();
                assert_eq!(halted.why, Why::Refused);
                let next = &halted.report.next_step;
                assert!(
                    next.contains("without a name, or from another place"),
                    "{next}"
                );
                assert!(!next.contains("a kind it does not know"), "{next}");
            };
            assert_eq!(rig.ids(tab).len(), 70);
            assert_eq!(rig.collection(tab).unread(), 0, "it is not counted");
            says_why(rig.collection(tab).halted());
            let listed = rig.front.firestore.listed(&users).unwrap();
            assert_eq!((listed.entries().len(), listed.unread()), (50, 0));
            says_why(listed.halted());
            // The page after it does not pass over the document in silence.
            rig.read(Reading::MoreInTab(tab));
            assert_eq!(rig.ids(tab).len(), 70);
            says_why(rig.collection(tab).halted());

            rig.put("users/u0070", json!({}));
            rig.read(Reading::Again(tab));
            rig.read(Reading::ListAgain(users.clone(), None));
            assert_eq!((rig.ids(tab).len(), rig.why(tab)), (120, None));
            assert_eq!(rig.ids(tab)[70], "u0070");
            let listed = rig.front.firestore.listed(&users).unwrap();
            assert!(listed.halted().is_none() && listed.entries().len() >= 50);
        }
    }

    #[test]
    fn what_helps_where_no_page_was_asked_for_is_not_said_of_a_page() {
        covers!("SEC-061", "FS-047");
        let mut rig = with_unread(2, &[]);
        let tab = rig.open("users");
        rig.change(tab, Form::add_aggregation);
        *rig.network.instead.lock().unwrap() = Some("<html>no</html>".to_owned());
        rig.read(Reading::Calculate(tab));
        let total = rig
            .collection(tab)
            .totals()
            .halted()
            .unwrap()
            .report
            .next_step
            .clone();
        assert!(
            total.contains("a value of a kind it does not know"),
            "{total}"
        );
        // Emulators have no list of databases that could be refused.
        let broken = Error::new(Category::Internal, error_code!("clients.answer_unexpected"));
        let list = &refusal(&broken, "", Sought::Databases).next_step;
        let page = refusal(&broken, "", Sought::Listing).next_step;
        assert!(page.contains("ask for fewer documents"), "{page}");
        for other in [&total, list] {
            assert!(
                !other.contains("without a name") && !other.contains("fewer"),
                "{other}"
            );
        }
    }

    /// Each says what helps there: one document cannot be asked for in smaller parts by its name,
    /// and a page can.
    #[test]
    fn an_answer_that_is_too_large_says_what_helps_for_a_document_and_for_a_page() {
        covers!("SEC-061", "ARC-050");
        const PAGE: &str = "Set a smaller page size in the menu of the tab, or have the query \
                            return fewer fields.";
        const ALONE: &str = "This document is too large to be shown here.";
        let of = |halted: &Halted| {
            let report = &halted.report;
            assert_eq!(report.detail, "http.body_too_large");
            assert!(!report.next_step.contains("Change the query"));
            assert!(!report.next_step.contains("Restart"));
            report.next_step.clone()
        };
        let mut rig = with_unread(2, &[]);
        *rig.network.too_large.lock().unwrap() = true;
        let document = rig.open("users/u0000");
        let halted = rig.front.firestore.document(document).unwrap().halted();
        let next = of(halted.unwrap());
        assert!(next.starts_with(ALONE) && !next.contains("page"), "{next}");

        // A collection as it is opened, and one with a query of its own.
        let tab = rig.open("users");
        let next = of(rig.collection(tab).halted().unwrap());
        assert!(next.ends_with(PAGE), "{next}");
        *rig.network.too_large.lock().unwrap() = false;
        rig.read(Reading::Again(tab));
        let name = Draft::String("Ada".to_owned());
        rig.only(tab, "name", Operator::Compares(FieldOperator::Equal), name);
        rig.read(Reading::Run(tab));
        assert_eq!(rig.why(tab), None);
        *rig.network.too_large.lock().unwrap() = true;
        rig.read(Reading::Again(tab));
        let next = of(rig.collection(tab).halted().unwrap());
        assert!(next.ends_with(PAGE), "{next}");

        // The line of a target in a result of several.
        *rig.network.too_large.lock().unwrap() = false;
        let (mut rig, tab) = Rig::with_two_databases(3, 3);
        *rig.network.too_large.lock().unwrap() = true;
        rig.run_on(tab, &["(default)", "other"]);
        let next = of(rig.result().lines()[0].halted.as_ref().unwrap());
        assert!(next.ends_with(PAGE), "{next}");
    }

    #[test]
    fn what_is_done_with_everything_shown_is_refused_with_the_number() {
        covers!("SEC-061");
        for (unread, refused) in [(&[][..], false), (&[1][..], true)] {
            let mut rig = with_unread(3, unread);
            let tab = rig.open("users");
            assert_eq!(rig.front.firestore.refuses_all(tab), refused);
            assert_eq!(rig.front.firestore.writing.take_news().len(), unread.len());
            // Nothing is selected, so nothing selected stands for everything.
            let collection = rig.front.firestore.collection(tab).unwrap();
            assert!(collection.why_not_selected().is_none());
        }
    }
}
