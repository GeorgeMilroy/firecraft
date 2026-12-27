//! Saved views: what they keep, where their filter values are given back, and which one a
//! collection opens with.

#[cfg(test)]
mod a_saved_view {
    use std::sync::Arc;

    use firecraft_engine::commands::data_views::{List, ListOutput, ListParams};
    use firecraft_engine::commands::view_state::Service;
    use firecraft_model::firestore::query::FieldOperator;
    use firecraft_model::firestore::{Edition, FieldPath};
    use firecraft_testkit::covers;
    use serde_json::json;

    use super::super::super::Reading;
    use super::super::super::collection::DataView;
    use super::super::super::columns::{Arrange, pattern};
    use super::super::super::query::form::{Compared, Operator};
    use super::super::super::query::local::{LocalFilter, Together};
    use super::super::super::spot::Spot;
    use super::super::super::views::ViewDeed;
    use super::super::Rig;
    use crate::app::front::Action;
    use crate::app::workspace::model::TabId;
    use crate::data_views::editors::Draft;
    use crate::data_views::layout::ColumnKey;
    use crate::data_views::previews::RecordPreview;
    use crate::dates::SystemTime;

    const SECRET: &str = "4711";

    fn field(name: &str) -> ColumnKey {
        ColumnKey::Field(FieldPath::of(name).unwrap())
    }

    impl Rig {
        fn with_three_orders() -> (Self, TabId) {
            let mut rig = Self::new();
            for (id, total) in [("a", "1"), ("b", SECRET), ("c", "3")] {
                rig.put(
                    &format!("orders/{id}"),
                    json!({
                        "note": {"stringValue": format!("n{id}")},
                        "total": {"integerValue": total},
                    }),
                );
            }
            let tab = rig.open("orders");
            (rig, tab)
        }

        pub(in super::super) fn filters_by(
            &mut self,
            tab: TabId,
            how: impl FnOnce(&mut LocalFilter),
        ) {
            let (settings, _) = self.front.display();
            let time = Arc::new(firecraft_ports::fakes::FakeTimeFormat::default());
            let display = (settings, SystemTime::new(time));
            let collection = self.collection(tab);
            collection.change_filter(how, display, Edition::Standard);
        }

        pub(in super::super) fn does(&mut self, deed: ViewDeed) {
            self.read(Reading::Views(deed));
        }

        pub(in super::super) fn saves_view(&mut self, tab: TabId, name: &str, replace: bool) {
            let name = name.to_owned();
            self.does(ViewDeed::Save { tab, name, replace });
        }

        fn applies(&mut self, tab: TabId, name: &str) {
            self.does(ViewDeed::Apply(tab, name.to_owned()));
        }

        fn views_at(&self, connection: &str) -> ListOutput {
            self.call::<List>(ListParams {
                service: Service::Firestore,
                pattern: "orders".into(),
                connection: Some(connection.into()),
                database: Some("(default)".into()),
            })
        }

        fn passing(&self, tab: TabId) -> Option<usize> {
            let collection = self.front.firestore.collection(tab).unwrap();
            collection.passes().map(|it| it.len())
        }

        /// The three orders as a view: ordered, a column hidden, and filtered to one of them.
        fn with_a_view() -> (Self, TabId) {
            let (mut rig, tab) = Self::with_three_orders();
            rig.filters_by(tab, |filter| {
                filter.set_text("nb");
                filter.conditions_mut().change(|form| {
                    let id = form.add_condition(form.root().id).unwrap();
                    form.set_field(id, "total");
                    form.set_operator(id, Operator::Compares(FieldOperator::Equal));
                    form.set_draft(id, Draft::Integer(SECRET.into()));
                });
            });
            assert_eq!(rig.passing(tab), Some(1));
            rig.arrange(tab, Arrange::Hide(field("note"), true));
            rig.collection(tab).sort_loaded(Some(("total", true)));
            rig.saves_view(tab, "Mine", false);
            assert_eq!(rig.collection(tab).laid().saved_view(), Some("Mine"));
            // What is remembered for the pattern is another layout.
            rig.does(ViewDeed::Leave(tab));
            rig.arrange(tab, Arrange::Reset);
            assert_eq!(
                (rig.drawn(tab), rig.passing(tab)),
                ("/ note total".into(), None)
            );
            rig.forget();
            (rig, tab)
        }
    }

    #[test]
    fn shows_no_value_of_its_filter_on_another_connection() {
        covers!("UX-213", "UX-359");
        let (mut rig, _) = Rig::with_a_view();
        let there = rig.add_emulator("demo-other", "There");
        rig.settle();
        let views = rig.views_at(&there);
        assert!(views.views[0].filter_values_withheld);
        let shown = serde_json::to_string(&views).unwrap();
        assert!(shown.contains("total") && !shown.contains(SECRET) && !shown.contains("nb"));

        rig.read(Reading::Open(
            Spot::database(&there, "(default)").at("orders"),
        ));
        let tab = rig.front.firestore_tab().unwrap().0;
        rig.applies(tab, "Mine");
        let collection = rig.collection(tab);
        assert_eq!(collection.laid().saved_view(), Some("Mine"));
        let filter = collection.filter();
        assert!(filter.text().is_empty() && filter.open && filter.is_unfinished());
        let form = filter.conditions().form();
        let condition = form.conditions()[0];
        assert_eq!(condition.field, "total");
        assert!(condition.compared == Compared::Value(Draft::Integer(String::new())));
        assert_eq!(rig.passing(tab), None, "nothing is filtered away");
        let said = rig.front.firestore.views.said.pop().unwrap().unwrap();
        assert!(said.contains("another connection"), "{said}");
        // Another database of the same connection is another place too.
        let reports = Spot::database(&rig.connection, "reports").at("orders");
        rig.read(Reading::Open(reports));
        let tab = rig.front.firestore_tab().unwrap().0;
        rig.applies(tab, "Mine");
        assert!(rig.collection(tab).filter().is_unfinished());
        assert!(rig.collection(tab).filter().text().is_empty());
    }

    #[test]
    fn brings_back_how_the_rows_were_shown_and_asks_no_server() {
        covers!("UX-213", "UX-359");
        let (mut rig, tab) = Rig::with_a_view();
        rig.collection(tab).looks.view = DataView::Json;
        rig.applies(tab, "Mine");
        assert_eq!(
            (rig.drawn(tab), rig.passing(tab)),
            ("/ total".into(), Some(1))
        );
        let collection = rig.collection(tab);
        assert_eq!(collection.looks.view, DataView::Table);
        assert_eq!(collection.sort(), [("total".into(), true)]);
        assert_eq!(collection.filter().text(), "nb");
        // What is changed in it is the tab's own, and no change of what the pattern remembers.
        rig.arrange(tab, Arrange::Add(field("extra")));
        assert_eq!(rig.drawn(tab), "/ total extra");
        rig.read(Reading::OpenInNewTab(rig.root().at("orders")));
        let other = rig.front.firestore_tab().unwrap().0;
        assert_eq!(rig.drawn(other), "/ note total");
        assert!(rig.collection(other).laid().saved_view().is_none());
        rig.does(ViewDeed::Leave(tab));
        assert_eq!(
            (rig.drawn(tab), rig.passing(tab)),
            ("/ note total".into(), None)
        );
        assert!(rig.collection(tab).sort().is_empty());
        assert_eq!(rig.sent(), 1, "only the tab that was opened read something");
    }

    #[test]
    fn is_replaced_only_when_that_is_asked_for() {
        covers!("UX-213");
        let (mut rig, tab) = Rig::with_a_view();
        rig.saves_view(tab, " Mine ", false);
        let refused = rig.front.firestore.views.refused.take().unwrap();
        assert!(refused.taken, "{}", refused.message);
        assert!(
            rig.views_at("other").views[0].filter_values_withheld,
            "it is as it was"
        );
        rig.saves_view(tab, "Mine", true);
        let views = rig.views_at("other").views;
        assert_eq!(views.len(), 1);
        assert!(!views[0].filter_values_withheld && views[0].view.filter.is_none());

        rig.saves_view(tab, "Other", false);
        let (from, to) = (String::from("Other"), String::from("Mine"));
        rig.does(ViewDeed::Rename { tab, from, to });
        let refused = rig.front.firestore.views.refused.take().unwrap();
        assert!(!refused.taken, "a renaming takes no other's place");
        let (from, to) = (String::from("Other"), String::from("Third"));
        rig.does(ViewDeed::Rename { tab, from, to });
        assert_eq!(rig.collection(tab).laid().saved_view(), Some("Third"));
        rig.saves_view(tab, "", false);
        assert!(rig.front.firestore.views.refused.is_some());
        // One that is not whole says nothing that could be saved.
        rig.filters_by(tab, |filter| {
            filter
                .conditions_mut()
                .change(|form| form.add_condition(form.root().id));
        });
        rig.saves_view(tab, "Half", false);
        let refused = rig.front.firestore.views.refused.take().unwrap();
        assert!(
            refused.message.contains("not finished"),
            "{}",
            refused.message
        );
        assert_eq!(rig.views_at("other").views.len(), 2);
    }

    #[test]
    fn keeps_what_closed_documents_show_and_so_does_the_session() {
        covers!("UX-213", "UX-024");
        let (mut rig, tab) = Rig::with_three_orders();
        let shown = |rig: &Rig, tab: TabId| {
            let laid = rig.front.firestore.laid(tab).unwrap();
            laid.preview().map(|it| RecordPreview::clone(it))
        };
        let template = RecordPreview::Template("{note}, {total|.2}".to_owned());
        let shows = |preview: &RecordPreview| Arrange::Preview(Some(Arc::new(preview.clone())));
        rig.arrange(tab, shows(&template));
        rig.saves_view(tab, "Mine", false);
        rig.does(ViewDeed::Leave(tab));
        rig.arrange(tab, shows(&RecordPreview::Whole));
        rig.applies(tab, "Mine");
        assert_eq!(shown(&rig, tab), Some(template.clone()));
        // Changed there it is the tab's own, and neither the view's nor the pattern's.
        let fields = RecordPreview::Fields(vec![FieldPath::of("total").unwrap()]);
        rig.arrange(tab, shows(&fields));
        rig.settle();
        let mut again = rig.started_again();
        let tab = again.front.firestore_tab().unwrap().0;
        again.read(Reading::Load(tab));
        assert_eq!(again.collection(tab).laid().saved_view(), Some("Mine"));
        assert_eq!(shown(&again, tab), Some(fields));
        again.applies(tab, "Mine");
        assert_eq!(shown(&again, tab), Some(template));
        again.does(ViewDeed::Leave(tab));
        assert_eq!(shown(&again, tab), Some(RecordPreview::Whole));
    }

    #[test]
    fn is_deleted_once_that_was_confirmed() {
        covers!("UX-213");
        let (mut rig, tab) = Rig::with_a_view();
        rig.does(ViewDeed::AskDelete(tab, "Mine".into()));
        assert!(rig.front.firestore.views.removing.is_some());
        rig.does(ViewDeed::Delete(false));
        assert_eq!(rig.views_at("other").views.len(), 1);
        rig.does(ViewDeed::AskDelete(tab, "Mine".into()));
        rig.does(ViewDeed::Delete(true));
        assert!(rig.views_at("other").views.is_empty());
        let shown = rig.front.firestore.views_in(tab).unwrap().ready().unwrap();
        assert!(shown.views.is_empty(), "it is read again at once");
    }

    #[test]
    fn that_is_the_default_is_how_a_collection_opens_but_not_how_a_tab_comes_back() {
        covers!("UX-213", "UX-024");
        let (mut rig, tab) = Rig::with_a_view();
        let name = String::from("Mine");
        rig.does(ViewDeed::Default {
            tab,
            name,
            on: true,
        });
        assert_eq!(
            rig.drawn(tab),
            "/ note total",
            "what is open stays as it is"
        );
        rig.read(Reading::OpenInNewTab(rig.root().at("orders")));
        let opened = rig.front.firestore_tab().unwrap().0;
        assert_eq!(
            (rig.drawn(opened), rig.passing(opened)),
            ("/ total".into(), Some(1))
        );
        assert_eq!(rig.collection(opened).sort(), [("total".into(), true)]);
        rig.arrange(opened, Arrange::Width(field("total"), Some(77.0)));
        rig.settle();

        let mut again = rig.started_again();
        let tabs: Vec<TabId> = again
            .front
            .workspace
            .tabs()
            .iter()
            .filter(|it| Spot::of(&it.visit().place).is_some_and(|it| it.id() == "orders"))
            .map(|it| it.id())
            .collect();
        for tab in &tabs {
            again.act(Action::ShowTab(*tab));
            again.read(Reading::Load(*tab));
        }
        // The first one was shown without a view, and the second has its own columns still.
        assert_eq!(again.collection(tabs[0]).laid().saved_view(), None);
        assert_eq!(again.drawn(tabs[0]), "/ note total");
        let second = again.collection(tabs[1]);
        assert_eq!(second.laid().saved_view(), Some("Mine"));
        assert_eq!(second.laid().width_of(&field("total")), Some(77.0));
        assert_eq!(again.drawn(tabs[1]), "/ total");
        assert_eq!(again.passing(tabs[1]), None, "the session keeps no value");

        // It stays the view of the tab on another connection, without the filter.
        let there = again.add_emulator("demo-other", "There");
        again.settle();
        again.act(Action::SetConnection(tabs[1], there));
        again.read(Reading::Load(tabs[1]));
        let moved = again.collection(tabs[1]);
        assert_eq!(moved.laid().saved_view(), Some("Mine"));
        assert!(moved.filter().is_empty());
    }

    #[test]
    fn means_the_same_ids_under_another_document() {
        covers!("UX-213");
        let mut rig = Rig::new();
        for user in ["ada", "bob"] {
            for id in ["one", "two"] {
                rig.put(&format!("users/{user}/orders/{id}"), json!({}));
            }
        }
        let named = |rig: &mut Rig, tab: TabId, id: &str| {
            rig.filters_by(tab, |filter| {
                filter.conditions_mut().change(|form| {
                    let at = form.add_condition(form.root().id).unwrap();
                    form.set_field(at, "__name__");
                    form.set_operator(at, Operator::Compares(FieldOperator::Equal));
                    form.set_draft(at, Draft::String(id.to_owned()));
                });
            });
        };
        let ada = rig.open("users/ada/orders");
        named(&mut rig, ada, "two");
        assert_eq!(rig.passing(ada), Some(1));
        rig.saves_view(ada, "Second", false);
        let kept = rig.call::<List>(ListParams {
            service: Service::Firestore,
            pattern: pattern("users/ada/orders", false),
            connection: Some(rig.connection.clone()),
            database: Some("(default)".into()),
        });
        let kept = serde_json::to_string(&kept).unwrap();
        assert!(kept.contains("two") && !kept.contains("users"), "{kept}");
        rig.read(Reading::OpenInNewTab(rig.root().at("users/bob/orders")));
        let bob = rig.front.firestore_tab().unwrap().0;
        assert_ne!(ada, bob);
        let said = rig.front.firestore.views.said.len();
        rig.applies(bob, "Second");
        assert_eq!(rig.passing(bob), Some(1), "its own document of that ID");
        assert_eq!(rig.front.firestore.views.said.len(), said);
        rig.applies(ada, "Second");
        assert_eq!(rig.passing(ada), Some(1));

        // One that names the document of another collection hides nothing, and says so.
        let old = r#"{"query":"{\"firecraft\":\"query\",\"formatVersion\":1,\"parent\":\"\",\"structuredQuery\":{\"from\":[{\"collectionId\":\"filter\"}],\"where\":{\"fieldFilter\":{\"field\":{\"fieldPath\":\"__name__\"},\"op\":\"EQUAL\",\"value\":{\"referenceValue\":\"projects/demo-project/databases/(default)/documents/users/ada/orders/two\"}}}}}","text":""}"#;
        rig.filters_by(bob, |filter| {
            filter.clear();
            let together = filter.put_together(old, Some(old));
            assert_eq!(together, Together::OtherDocuments);
            assert!(filter.is_unfinished());
        });
        assert_eq!(rig.passing(bob), None);
        rig.filters_by(ada, |filter| {
            filter.clear();
            assert_eq!(filter.put_together(old, Some(old)), Together::Whole);
        });
        assert_eq!(rig.passing(ada), Some(1));
    }

    #[test]
    fn that_is_damaged_filters_nothing() {
        covers!("UX-213", "SEC-061");
        let (mut rig, tab) = Rig::with_three_orders();
        let deep = "[".repeat(50_000);
        let nested = r#"{"text":false,"query":"{\"firecraft\":\"query\"}"}"#;
        for odd in ["", "7", "{}", nested, &deep, r#"{"text":7,"query":[]}"#] {
            rig.filters_by(tab, |filter| {
                let together = filter.put_together(odd, Some(odd));
                assert!(together != Together::Whole || filter.is_empty());
                assert!(filter.is_empty(), "{odd:.40}");
            });
            assert_eq!(rig.passing(tab), None);
        }
    }
}
