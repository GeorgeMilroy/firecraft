//! Documents that cannot be read: their number stays beside the rows, and nothing is done with
//! everything while it leaves them out (SEC-061).

#[cfg(test)]
mod counted {
    use firecraft_testkit::covers;
    use serde_json::json;

    use super::super::{Mood, Reading, Rig, SECRET, Why};
    use crate::app::front::firestore::writing::{Sheet, WriteDeed};
    use crate::app::workspace::model::TabId;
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

    fn delete(rig: &Rig, tab: TabId) -> WriteDeed {
        let collection = rig.front.firestore.collection(tab).unwrap();
        let rows = collection
            .selected()
            .iter()
            .map(|at| &collection.rows()[*at]);
        let spots = rows.map(|row| rig.root().at(format!("users/{}", row.id)));
        WriteDeed::Delete(tab, spots.collect())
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
        assert!(rig.front.firestore.writing.sheet().is_none());
        let news = rig.front.firestore.writing.take_news();
        let said = news.last().unwrap();
        assert_eq!(said.status, Status::Warning);
        assert!(
            said.text
                .starts_with("1 document of this result cannot be read here")
        );

        // The same rows picked as a range, and one of them alone.
        rig.collection(tab).select(0..4, Some(0));
        let picked = delete(&rig, tab);
        rig.read(Reading::Write(picked));
        assert!(matches!(
            rig.front.firestore.writing.sheet(),
            Some(Sheet::Question(_))
        ));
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
            assert!(!rig.front.firestore.refuses_selected(tab));
        }
    }
}
