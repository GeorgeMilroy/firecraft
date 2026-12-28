//! What is shown over a tab to be read only.

#[cfg(test)]
mod a_peek {
    use firecraft_model::firestore::Value;
    use firecraft_model::firestore::query::FieldOperator;
    use firecraft_testkit::covers;
    use serde_json::json;

    use super::super::{Action, Found, Mood, Reading, Rig, TabId, tab_name};
    use crate::app::front::firestore::peek::Peek;
    use crate::app::front::firestore::query::Mode;
    use crate::app::front::firestore::query::form::Operator;
    use crate::app::layout::LayoutClass;
    use crate::data_views::editors::Draft;

    impl Rig {
        fn peeks(&mut self, path: &str, told: bool) {
            let spot = self.root().at(path);
            self.read(Reading::Peek {
                spot,
                line: None,
                told,
            });
        }

        fn peek(&self) -> &Peek {
            self.front.firestore.peek().unwrap()
        }

        fn status(&self) -> Option<Value> {
            let row = self.peek().shown_document()?.row()?;
            row.fields.get("status").cloned()
        }

        fn reads(&self, tab: TabId) -> u64 {
            let meter = &self.front.firestore.meter;
            let figures = meter.of_tab(&tab_name(tab), &self.root(), true);
            figures.exact.reads
        }
    }

    fn paid() -> Option<Value> {
        Some(Value::String(String::from("paid")))
    }

    #[test]
    fn at_what_the_tab_has_loaded_reads_nothing_and_at_another_is_one_read() {
        covers!("FS-140");
        let mut rig = Rig::with_orders();
        rig.put("users/ada", json!({"status": {"stringValue": "paid"}}));
        let tab = rig.open("orders");
        rig.collection(tab).select([3, 4], Some(4));
        let before = rig.reads(tab);
        rig.forget();
        rig.peeks("orders/o02", false);
        assert_eq!((rig.sent(), rig.status()), (0, paid()));
        assert!(rig.peek().is_from_tab() && !rig.peek().asks());

        // Nothing is read before what it costs was said, and then once.
        rig.peeks("users/ada", false);
        assert!(rig.peek().asks() && !rig.peek().is_from_tab());
        rig.settle();
        assert_eq!((rig.sent(), rig.status()), (0, None));
        rig.read(Reading::ReadPeek);
        assert_eq!((rig.sent(), rig.status()), (1, paid()));
        assert_eq!(rig.reads(tab), before + 1, "the tab counts it");
        rig.peeks("users/ada", true);
        assert_eq!((rig.sent(), rig.status()), (2, paid()));
        rig.peeks("users/nobody", true);
        let found = rig.peek().shown_document().unwrap().found();
        assert!(matches!(found, Some(Found::Missing { gone: false, .. })));

        // The tab is as it was.
        rig.read(Reading::ClosePeek);
        assert!(rig.front.firestore.peek().is_none());
        assert_eq!(rig.focused(), tab);
        let selected: Vec<usize> = rig.collection(tab).selected().iter().copied().collect();
        assert_eq!((selected, rig.ids(tab).len()), (vec![3, 4], 20));
        // A collection is no item to peek at.
        rig.peeks("orders", true);
        assert!(rig.front.firestore.peek().is_none());
    }

    #[test]
    fn at_a_row_with_some_of_the_fields_reads_the_document() {
        covers!("FS-140");
        let mut rig = Rig::with_orders();
        let tab = rig.open("orders");
        let edition = rig.front.firestore.edition_in(tab);
        let builder = &mut rig.collection(tab).builder;
        builder.set_mode(Mode::Json, edition);
        builder.set_text(
            r#"{"select": {"fields": [{"fieldPath": "total"}]}, "from": [{"collectionId": "orders"}]}"#,
        );
        rig.read(Reading::Run(tab));
        assert!(rig.collection(tab).is_partial());
        rig.forget();
        rig.peeks("orders/o02", false);
        assert!(rig.peek().asks(), "the row is not the document");
        rig.read(Reading::ReadPeek);
        assert_eq!((rig.sent(), rig.status()), (1, paid()));
    }

    #[test]
    fn is_let_go_with_its_read_when_the_tab_shows_something_else() {
        covers!("ARC-047", "SEC-091");
        let mut rig = Rig::with_orders();
        let tab = rig.open("orders");
        rig.forget();
        let spot = rig.root().at("secret/place");
        let peek = Reading::Peek {
            spot,
            line: None,
            told: true,
        };
        let shown = format!("{peek:?}");
        assert!(!shown.contains("place"), "{shown}");
        rig.front
            .perform(Action::Firestore(peek), LayoutClass::Expanded);
        let shown = format!("{:?}", rig.peek());
        assert!(!shown.contains("secret"), "{shown}");
        rig.front
            .perform(Action::CloseTab(tab), LayoutClass::Expanded);
        assert!(rig.front.firestore.peek().is_none());
        rig.settle();
        assert_eq!(rig.sent(), 0, "it was not sent yet, and is not any more");
        // Without a tab there is nothing to show it over.
        while let Some(tab) = rig.front.workspace.focused_tab().map(|tab| tab.id()) {
            rig.act(Action::CloseTab(tab));
        }
        rig.peeks("orders/o01", true);
        assert!(rig.front.firestore.peek().is_none());
    }

    #[test]
    fn opens_in_a_tab_of_its_own_without_reading_again() {
        covers!("FS-140", "UX-023");
        let mut rig = Rig::with_orders();
        rig.put("users/ada", json!({"status": {"stringValue": "paid"}}));
        let tab = rig.open("orders");
        let equal = Operator::Compares(FieldOperator::Equal);
        rig.only(tab, "status", equal, Draft::String(String::from("paid")));
        rig.forget();
        rig.peeks("users/ada", true);
        rig.read(Reading::OpenPeeked);
        let opened = rig.focused();
        assert!(opened != tab && rig.front.firestore.peek().is_none());
        assert_eq!(rig.sent(), 1);
        let document = rig.front.firestore.document(opened).unwrap();
        assert_eq!(
            document.row().unwrap().fields.get("status"),
            paid().as_ref()
        );
        assert!(rig.front.workspace.tab(opened).unwrap().loaded());
        assert_eq!(rig.collection(tab).rows().len(), 20, "the tab stays");

        // What was not read yet is read by its tab, once.
        rig.put("users/bob", json!({}));
        rig.act(Action::ShowTab(tab));
        rig.peeks("users/bob", false);
        rig.read(Reading::OpenPeeked);
        assert_eq!(rig.sent(), 2);
        assert!(rig.focused() != tab && rig.focused() != opened);
        assert!(rig.front.firestore.document(rig.focused()).is_some());

        // Of a path without a document, the tab lists what lies below it (FS-007).
        rig.act(Action::ShowTab(tab));
        rig.peeks("users/ghost", true);
        assert_eq!(rig.sent(), 3);
        rig.read(Reading::OpenPeeked);
        assert_eq!(rig.sent(), 4);
        let below = rig.root().at("users/ghost");
        assert!(rig.front.firestore.listed(&below).unwrap().is_read());
    }

    #[test]
    fn that_was_stopped_or_refused_says_so_and_reads_again() {
        covers!("ARC-047");
        let mut rig = Rig::with_orders();
        let _ = rig.open("users");
        rig.mood(Mood::Refuses);
        rig.peeks("orders/o02", true);
        let halted = |rig: &Rig| {
            let document = rig.peek().shown_document().unwrap();
            document
                .halted()
                .map(|halted| halted.report.next_step.clone())
        };
        assert!(halted(&rig).unwrap().contains("datastore.entities.get"));
        rig.mood(Mood::Answers);
        rig.read(Reading::ReadPeek);
        assert_eq!((halted(&rig), rig.status()), (None, paid()));
        let spot = rig.root().at("orders/o04");
        rig.front.perform(
            Action::Firestore(Reading::Peek {
                spot,
                line: None,
                told: true,
            }),
            LayoutClass::Expanded,
        );
        rig.read(Reading::StopPeek);
        assert!(halted(&rig).is_some() && rig.status().is_none());
    }
}
