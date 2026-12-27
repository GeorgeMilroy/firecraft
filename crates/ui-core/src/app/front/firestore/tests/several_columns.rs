//! The columns of a result of several targets: their layout, the saved views of a pattern that the
//! targets share, what the session keeps of them, and the ranges and starts of a query there.

#[cfg(test)]
mod a_result {
    use firecraft_engine::commands::data_views::{GetLayout, GetLayoutParams, List, ListParams};
    use firecraft_engine::commands::view_state::Service;
    use firecraft_model::firestore::FieldPath;
    use firecraft_model::firestore::query::{Query, read_query};
    use firecraft_testkit::covers;
    use serde_json::json;

    use super::super::super::Reading;
    use super::super::super::collection::{DataView, Item};
    use super::super::super::columns::Arrange;
    use super::super::super::remember::Scrolled;
    use super::super::super::several::goal::{Goal, Way, kept, read_kept};
    use super::super::super::spot::Spot;
    use super::super::super::views::ViewDeed;
    use super::super::Rig;
    use crate::app::front::Action;
    use crate::app::workspace::model::TabId;
    use crate::data_views::layout::{ColumnKey, ColumnLayout, LayoutColumn};
    use crate::data_views::previews::RecordPreview;

    const SECRET: &str = "nickname";
    const BOTH: [&str; 2] = ["(default)", "other"];

    fn field(path: &str) -> ColumnKey {
        ColumnKey::Field(FieldPath::parse(path).unwrap())
    }

    impl Rig {
        /// Four orders in each of two databases; those of the second have a field more.
        fn with_orders_in_two() -> (Self, TabId) {
            let (mut rig, tab) = Self::with_two_databases(0, 0);
            for (at, name) in ["ann", "bea", "bo", "cy"].into_iter().enumerate() {
                for (database, id) in [("(default)", "a"), ("other", "b")] {
                    let mut fields = json!({
                        "name": {"stringValue": name},
                        "place": {"mapValue": {"fields": {
                            "city": {"stringValue": "Oslo"},
                            "zip": {"integerValue": "150"},
                        }}},
                        "total": {"integerValue": at.to_string()},
                    });
                    if database == "other" {
                        fields["nickname"] = json!({"stringValue": "x"});
                    }
                    let mut documents = rig.network.documents.lock().unwrap();
                    documents.put(database, &format!("orders/{id}{at}"), fields);
                }
            }
            let connection = rig.connection.clone();
            rig.knows_other(&connection);
            rig.read(Reading::Refresh(tab));
            rig.forget();
            (rig, tab)
        }

        fn laid_out(&self, tab: TabId) -> String {
            let laid = self.front.firestore.laid(tab).unwrap();
            let names = laid.shown_columns().iter().map(|it| it.name());
            names.collect::<Vec<_>>().join(" ")
        }

        fn view_of(&self, tab: TabId) -> Option<String> {
            let laid = self.front.firestore.laid(tab).unwrap();
            laid.saved_view().map(str::to_owned)
        }

        fn said(&mut self) -> String {
            let said = std::mem::take(&mut self.front.firestore.views.said);
            let said = said.into_iter().map(|it| it.unwrap_or_else(|why| why));
            said.collect::<Vec<_>>().join(" ")
        }

        fn is_remembered(&self) -> bool {
            let params = GetLayoutParams {
                service: Service::Firestore,
                pattern: "orders".into(),
            };
            self.call::<GetLayout>(params).layout.is_some()
        }

        /// Runs `query` of the orders in both databases.
        fn runs_on_both(&mut self, tab: TabId, query: &serde_json::Value) -> TabId {
            let query = query_of(query);
            self.collection(tab).write_query(&query);
            self.run_on(tab, &BOTH)
        }

        /// Runs the query on the orders and on another collection, with a path of its own.
        fn runs_on_two_paths(&mut self, tab: TabId) -> TabId {
            self.act(Action::ShowTab(tab));
            self.read(Reading::ChooseTargets(tab));
            let choosing = self.front.firestore.choosing.as_mut().unwrap();
            assert!(choosing.add_path("carts", false));
            self.read(Reading::RunOnTargets(true));
            self.front()
        }
    }

    fn query_of(structured: &serde_json::Value) -> Query {
        let mut structured = structured.clone();
        structured["from"] = json!([{"collectionId": "orders"}]);
        let text = json!({"firecraft": "query", "formatVersion": 1, "parent": "",
            "structuredQuery": structured});
        read_query(text.to_string().as_bytes()).unwrap()
    }

    fn compared(field: &str, op: &str, value: &serde_json::Value) -> serde_json::Value {
        json!({"fieldFilter": {"field": {"fieldPath": field}, "op": op, "value": value}})
    }

    fn both(filters: [serde_json::Value; 2]) -> serde_json::Value {
        json!({"where": {"compositeFilter": {"op": "AND", "filters": filters}}})
    }

    #[test]
    fn has_the_columns_of_the_pattern_that_its_targets_share() {
        covers!("UX-213");
        let (mut rig, tab) = Rig::with_orders_in_two();
        rig.arrange(tab, Arrange::Hide(field("total"), true));
        let result = rig.run_on(tab, &BOTH);
        // The layout is there, and a field that only the second target has comes last.
        assert_eq!(rig.laid_out(result), "/ name place nickname");
        // A change in one is taken over by the other, and asks no server.
        rig.forget();
        rig.arrange(result, Arrange::Split(field("place"), true));
        rig.arrange(result, Arrange::Add(field("place.floor")));
        let split = "/ name place.city place.zip place.floor nickname";
        assert_eq!(rig.laid_out(result), split);
        assert_eq!(rig.laid_out(tab), split.replace(" nickname", ""));
        assert_eq!(rig.sent(), 0);
        assert!(rig.is_remembered());
        // What is read anew has them too, and the table is not drawn by the fields alone.
        rig.read(Reading::Refresh(result));
        assert_eq!(rig.laid_out(result), split);
    }

    #[test]
    fn of_several_patterns_keeps_its_columns_to_itself() {
        covers!("UX-213", "UX-024", "UX-021");
        let (mut rig, tab) = Rig::with_orders_in_two();
        rig.put("carts/c", json!({"total": {"integerValue": "1"}}));
        let result = rig.runs_on_two_paths(tab);
        rig.arrange(result, Arrange::Hide(field("name"), true));
        rig.arrange(result, Arrange::Width(field("total"), Some(120.0)));
        let hidden = "/ place total";
        assert_eq!(rig.laid_out(result), hidden);
        assert_eq!(rig.laid_out(tab), "/ name place total");
        assert!(!rig.is_remembered());
        assert!(rig.front.firestore.laid(result).unwrap().is_of_several());
        // No view is saved for it, since a view is of one pattern.
        rig.saves_view(result, "Mine", false);
        assert!(rig.front.firestore.views_in(result).is_none());
        assert_eq!((rig.said(), rig.view_of(result)), (String::new(), None));
        // They go with a copy, and come back once it was unloaded, and after a restart.
        rig.act(Action::DuplicateTab(result));
        let copy = rig.front();
        rig.read(Reading::Load(copy));
        assert_eq!(rig.laid_out(copy), hidden);
        rig.arrange(copy, Arrange::Hide(field("name"), false));
        assert_eq!(rig.laid_out(result), hidden);
        rig.act(Action::ShowTab(result));
        rig.read(Reading::Clear(result));
        rig.read(Reading::Load(result));
        assert_eq!(rig.laid_out(result), hidden);
        let mut rig = rig.started_again();
        let result = rig.front();
        rig.read(Reading::Load(result));
        assert_eq!(rig.laid_out(result), hidden);
        let laid = rig.front.firestore.laid(result).unwrap();
        assert_eq!(laid.width_of(&field("total")), Some(120.0));
    }

    #[test]
    fn shows_the_columns_of_a_view_and_says_what_it_leaves_out() {
        covers!("UX-213", "UX-024", "SEC-091");
        let (mut rig, tab) = Rig::with_orders_in_two();
        rig.arrange(tab, Arrange::Hide(field("name"), true));
        rig.collection(tab).sort_loaded(Some(("total", true)));
        rig.saves_view(tab, "Mine", false);
        rig.does(ViewDeed::Leave(tab));
        rig.arrange(tab, Arrange::Reset);
        let result = rig.run_on(tab, &BOTH);
        assert_eq!(rig.view_of(result), None);
        let _ = rig.said();
        rig.forget();
        rig.does(ViewDeed::Apply(result, "Mine".into()));
        assert_eq!(rig.laid_out(result), "/ place total nickname");
        assert!(rig.said().contains("without its order"));
        // The documents stay in the order of the targets.
        assert_eq!(rig.rows_of()[..5], ["a0", "a1", "a2", "a3", "b0"]);
        // A change belongs to the tab, not to the pattern or the view.
        rig.arrange(result, Arrange::Hide(field("total"), true));
        assert_eq!(rig.laid_out(result), "/ place nickname");
        assert_eq!(rig.laid_out(tab), "/ name place total");
        // To replace the view would lose its order.
        rig.saves_view(result, "Mine", true);
        let refused = rig.front.firestore.views.refused.take().unwrap();
        assert!(refused.message.contains("order") && !refused.taken);
        rig.saves_view(result, "Narrow", false);
        assert_eq!(rig.view_of(result).as_deref(), Some("Narrow"));
        rig.arrange(result, Arrange::Hide(field("total"), false));
        rig.saves_view(result, "Narrow", true);
        rig.does(ViewDeed::Rename {
            tab: result,
            from: "Narrow".into(),
            to: "Slim".into(),
        });
        assert_eq!(rig.view_of(result).as_deref(), Some("Slim"));
        let views = rig.call::<List>(ListParams {
            service: Service::Firestore,
            pattern: "orders".into(),
            connection: None,
            database: None,
        });
        assert_eq!(views.views.len(), 2);
        assert_eq!(rig.sent(), 0);
        let printed = format!("{:?}", rig.front.firestore.laid(result).unwrap());
        assert!(!printed.contains(SECRET), "{printed}");
        // The next start has the view and the columns that the tab had.
        let mut rig = rig.started_again();
        let result = rig.front();
        rig.read(Reading::Load(result));
        assert_eq!(rig.view_of(result).as_deref(), Some("Slim"));
        assert_eq!(rig.laid_out(result), "/ place total nickname");
        rig.does(ViewDeed::Leave(result));
        assert_eq!(rig.view_of(result), None);
        assert_eq!(rig.laid_out(result), "/ name place total nickname");
    }

    #[test]
    fn replaces_no_view_that_says_what_closed_documents_show() {
        covers!("UX-213");
        let (mut rig, tab) = Rig::with_orders_in_two();
        let whole = Some(std::sync::Arc::new(RecordPreview::Whole));
        rig.arrange(tab, Arrange::Preview(whole));
        rig.saves_view(tab, "Mine", false);
        let result = rig.run_on(tab, &BOTH);
        rig.does(ViewDeed::Apply(result, "Mine".into()));
        rig.saves_view(result, "Mine", true);
        let refused = rig.front.firestore.views.refused.take().unwrap();
        assert!(refused.message.contains("preview"), "{}", refused.message);
        rig.saves_view(result, "Columns", false);
        rig.does(ViewDeed::Apply(tab, "Columns".into()));
        let laid = rig.front.firestore.laid(tab).unwrap();
        assert!(laid.preview().is_none(), "a result saves the columns alone");
    }

    #[test]
    fn replaces_no_view_that_shows_panels_and_says_what_it_leaves_out() {
        covers!("UX-213");
        let (mut rig, tab) = Rig::with_orders_in_two();
        let collection = rig.front.firestore.collection_mut(tab).unwrap();
        collection.looks.view = DataView::Panels;
        collection.choose_in_panel(0, Some(Item::Document("a1".into())));
        rig.saves_view(tab, "Mine", false);
        let result = rig.run_on(tab, &BOTH);
        let _ = rig.said();
        rig.does(ViewDeed::Apply(result, "Mine".into()));
        let said = rig.said();
        assert!(said.contains("panels"), "{said}");
        rig.saves_view(result, "Mine", true);
        let refused = rig.front.firestore.views.refused.take().unwrap();
        assert!(refused.message.contains("panels") && !refused.taken);
        // The path is still in it.
        rig.act(Action::ShowTab(tab));
        rig.does(ViewDeed::Leave(tab));
        rig.does(ViewDeed::Apply(tab, "Mine".into()));
        let collection = rig.front.firestore.collection(tab).unwrap();
        assert_eq!(collection.shown_panels().panels.len(), 2);
    }

    #[test]
    fn opens_with_the_default_view_but_comes_back_as_it_was() {
        covers!("UX-213");
        let (mut rig, tab) = Rig::with_orders_in_two();
        rig.arrange(tab, Arrange::Hide(field("name"), true));
        rig.saves_view(tab, "Mine", false);
        rig.does(ViewDeed::Leave(tab));
        rig.arrange(tab, Arrange::Reset);
        let before = rig.run_on(tab, &BOTH);
        rig.does(ViewDeed::Default {
            tab,
            name: "Mine".into(),
            on: true,
        });
        // What was opened before stays, also once it is loaded again.
        rig.act(Action::ShowTab(before));
        rig.read(Reading::Clear(before));
        rig.read(Reading::Load(before));
        assert_eq!(rig.view_of(before), None);
        let result = rig.run_on(tab, &BOTH);
        assert_eq!(rig.view_of(result).as_deref(), Some("Mine"));
        assert_eq!(rig.laid_out(result), "/ place total nickname");
        rig.does(ViewDeed::Leave(result));
        rig.act(Action::DuplicateTab(result));
        let copy = rig.front();
        rig.read(Reading::Load(copy));
        assert_eq!(rig.view_of(copy), None);
    }

    #[test]
    fn has_the_ranges_and_the_cursors_of_the_query_in_each_target() {
        covers!("FS-206");
        let (mut rig, tab) = Rig::with_orders_in_two();
        let text = |text: &str| json!({"stringValue": text});
        let number = |number: &str| json!({"integerValue": number});
        // Names that start with `b`.
        let starts = both([
            compared("name", "GREATER_THAN_OR_EQUAL", &text("b")),
            compared("name", "LESS_THAN", &text("c")),
        ]);
        rig.runs_on_both(tab, &starts);
        assert_eq!(rig.rows_of(), ["a1", "a2", "b1", "b2"]);
        // Totals between one and two.
        let between = both([
            compared("total", "GREATER_THAN_OR_EQUAL", &number("1")),
            compared("total", "LESS_THAN_OR_EQUAL", &number("2")),
        ]);
        rig.runs_on_both(tab, &between);
        assert_eq!(rig.rows_of(), ["a1", "a2", "b1", "b2"]);
        // A start that names a document means the one at the same path in the other database, and
        // the next page of a target goes on after its own last one.
        for at in 0..12_usize {
            let fields = json!({"total": number(&(at + 10).to_string())});
            let mut documents = rig.network.documents.lock().unwrap();
            for database in BOTH {
                documents.put(database, &format!("orders/c{at:02}"), fields.clone());
            }
        }
        let name = "projects/demo-project/databases/(default)/documents/orders/a1";
        let started = json!({
            "orderBy": [
                {"field": {"fieldPath": "total"}, "direction": "ASCENDING"},
                {"field": {"fieldPath": "__name__"}, "direction": "ASCENDING"},
            ],
            "startAt": {"values": [number("1"), {"referenceValue": name}], "before": false},
        });
        let result = rig.runs_on_both(tab, &started);
        let rows = rig.rows_of();
        assert_eq!((rows.len(), &*rows[0], &*rows[10]), (20, "a2", "b1"));
        rig.read(Reading::MoreOf(result, 0));
        rig.read(Reading::MoreOf(result, 1));
        let rows = rig.rows_of();
        assert_eq!((rows.len(), &*rows[13], &*rows[14]), (29, "c11", "b1"));
        assert_eq!(rows[28], "c11");
    }

    #[test]
    fn whose_query_names_a_document_is_of_one_collection() {
        covers!("FS-055");
        let (mut rig, tab) = Rig::with_orders_in_two();
        let name = "projects/demo-project/databases/(default)/documents/orders/a1";
        let named = json!({
            "orderBy": [{"field": {"fieldPath": "__name__"}, "direction": "ASCENDING"}],
            "startAt": {"values": [{"referenceValue": name}], "before": true},
        });
        rig.collection(tab).write_query(&query_of(&named));
        rig.read(Reading::ChooseTargets(tab));
        rig.choose_databases(&BOTH);
        let choosing = rig.front.firestore.choosing.as_mut().unwrap();
        assert_eq!(choosing.refusal(), None);
        assert!(choosing.add_path("carts", false));
        assert!(choosing.refusal().unwrap().contains("names a document"));
        rig.read(Reading::RunOnTargets(true));
        assert_eq!(rig.sent(), 0);
        rig.front
            .firestore
            .choosing
            .as_mut()
            .unwrap()
            .choose_path(1, false);
        rig.read(Reading::RunOnTargets(true));
        assert_eq!(rig.sent(), 2);
    }

    #[test]
    fn starts_after_a_document_in_a_tab_of_its_own_target() {
        covers!("FS-206");
        let (mut rig, tab) = Rig::with_orders_in_two();
        let ordered = json!({
            "orderBy": [{"field": {"fieldPath": "total"}, "direction": "DESCENDING"}],
        });
        let result = rig.runs_on_both(tab, &ordered);
        assert_eq!(rig.rows_of()[4..], ["b3", "b2", "b1", "b0"]);
        let there = Spot::database(&rig.connection, "other").at("orders");
        rig.forget();
        // One that the target did not bring is refused.
        let elsewhere = rig.root().at("orders/a2");
        let start = rig.front.firestore.starting_after(result, 1, &elsewhere);
        assert!(start.is_err());
        rig.read(Reading::StartAfter(result, 1, elsewhere));
        assert_eq!(rig.front(), result);
        rig.read(Reading::StartAfter(result, 1, there.below("b2")));
        let written = rig.front();
        assert_ne!(written, result);
        assert_eq!(rig.front.spot_of(written), Some(there));
        assert_eq!(rig.sent(), 0, "it is run by the user");
        rig.read(Reading::Run(written));
        assert_eq!(rig.ids(written), ["b1", "b0"]);
        assert_eq!(rig.front.firestore.several(result).unwrap().rows().len(), 8);
        // Of another collection it reads that one, not the one of the first target.
        for id in ["c1", "c2"] {
            rig.put(&format!("carts/{id}"), json!({}));
        }
        rig.collection(tab).write_query(&query_of(&json!({})));
        let result = rig.runs_on_two_paths(tab);
        let carts = rig.root().at("carts");
        rig.read(Reading::StartAfter(result, 1, carts.below("c1")));
        assert_eq!(rig.front.spot_of(rig.front()), Some(carts));
        rig.read(Reading::Run(rig.front()));
        assert_eq!(rig.ids(rig.front()), ["c2"]);
    }

    #[test]
    fn is_scrolled_back_once_it_is_read_again() {
        covers!("UX-308");
        let (mut rig, tab) = Rig::with_orders_in_two();
        let result = rig.run_on(tab, &BOTH);
        let at = Scrolled {
            down: 3.5,
            across: 40.0,
        };
        rig.act(Action::CloseTab(result));
        rig.front.firestore.result_left_scrolled(result, at);
        rig.act(Action::ReopenTab(0));
        let again = rig.front();
        assert_eq!(rig.front.firestore.take_result_scrolled(again), None);
        rig.read(Reading::Load(again));
        assert_eq!(rig.front.firestore.take_result_scrolled(again), Some(at));
        assert_eq!(rig.front.firestore.take_result_scrolled(again), None);
    }

    #[test]
    fn keeps_its_targets_when_its_columns_have_no_room() {
        covers!("UX-024");
        let goals = vec![Goal {
            connection: "c".into(),
            database: "(default)".into(),
            way: Way::Collection("orders".into()),
        }];
        let column = |name: String| {
            let mut column = LayoutColumn::new(field(&name));
            column.hidden = true;
            column
        };
        let small = ColumnLayout {
            columns: vec![column("a".into())],
            preview: None,
            name_width: None,
        };
        let text = kept(&goals, Some(&small)).unwrap();
        let (read, layout) = read_kept(Some(&text));
        assert!(read == goals && layout.unwrap().get(&field("a")).unwrap().hidden);
        let columns = (0..200).map(|at| column(format!("a{at}{}", "x".repeat(1_000))));
        let huge = ColumnLayout {
            columns: columns.collect(),
            preview: None,
            name_width: None,
        };
        let text = kept(&goals, Some(&huge)).unwrap();
        assert!(text.len() <= 65_536 + 8);
        assert!(read_kept(Some(&text)).0 == goals);
        // A damaged layout takes no target with it.
        let damaged = text.rsplit_once('\u{1f}').unwrap().0.to_owned();
        assert!(read_kept(Some(&format!("{damaged}\u{1f}[[[["))) == (goals, None));
    }
}
