//! The query of a collection's tab: written, checked, run, stopped and read on.

#[cfg(test)]
mod written {
    use firecraft_model::firestore::query::{
        Direction, FieldOperator, GroupOperator, Query, UnaryOperator, read_query, write_query,
    };
    use firecraft_model::firestore::{
        DatabaseName, Document, DocumentPath, Edition, Kind, Map, Value,
    };
    use firecraft_model::json::Style;
    use firecraft_model::typed_json::write_document;
    use firecraft_testkit::covers;
    use firecraft_testkit::documents::Mood;
    use serde_json::json;

    use super::super::{Action, Reading, Rig, SECRET, Why};
    use crate::app::front::firestore::collection::Collection;
    use crate::app::front::firestore::query::check::{At, Checked, Severity, collection_at};
    use crate::app::front::firestore::query::fields::completions;
    use crate::app::front::firestore::query::form::{
        Compared, Form, Function, Node, Operator, PartId,
    };
    use crate::app::front::firestore::query::index::{part_of, refusal_in};
    use crate::app::front::firestore::query::local::LocalFilter;
    use crate::app::front::firestore::query::totals::Total;
    use crate::app::front::firestore::query::{Builder, Mode, in_short};
    use crate::app::front::firestore::spot::Spot;
    use crate::app::workspace::model::TabId;
    use crate::data_views::editors::Draft;
    use crate::data_views::rows::More;
    use crate::data_views::settings::{DisplaySettings, FractionDigits};
    use crate::data_views::value::ShowContext;
    use crate::dates::{SystemTime, number};

    const EQUAL: Operator = Operator::Compares(FieldOperator::Equal);
    const IN: Operator = Operator::Compares(FieldOperator::In);

    fn text(text: &str) -> Draft {
        Draft::String(text.to_owned())
    }

    fn whole(number: i64) -> Draft {
        Draft::Integer(number.to_string())
    }

    fn this() -> DatabaseName {
        DatabaseName::new("demo-project", "(default)").unwrap()
    }

    fn builder() -> Builder {
        Builder::new(Spot::database("c", "(default)").at("orders"), this())
    }

    fn condition(form: &mut Form, to: PartId, field: &str, op: Operator, draft: Draft) -> PartId {
        let id = form.add_condition(to).unwrap();
        form.set_field(id, field);
        form.set_operator(id, op);
        form.set_draft(id, draft);
        id
    }

    fn checked(builder: &Builder) -> std::rc::Rc<Checked> {
        builder.checked(Edition::Standard)
    }

    fn query(builder: &Builder) -> Query {
        let checked = checked(builder);
        checked
            .runnable()
            .cloned()
            .unwrap_or_else(|| panic!("{:?}", checked.problems))
    }

    fn json_of(query: &Query) -> serde_json::Value {
        serde_json::from_str(&write_query(query, Style::Compact)).unwrap()
    }

    impl Rig {
        #[track_caller]
        pub(in crate::app::front::firestore::tests) fn collection(
            &mut self,
            tab: TabId,
        ) -> &mut Collection {
            self.front.firestore.collection_mut(tab).unwrap()
        }

        pub(in crate::app::front::firestore::tests) fn change<T>(
            &mut self,
            tab: TabId,
            how: impl FnOnce(&mut Form) -> T,
        ) -> T {
            self.collection(tab).builder.change(how)
        }

        /// Writes one condition in the tab.
        pub(in crate::app::front::firestore::tests) fn only(
            &mut self,
            tab: TabId,
            field: &str,
            op: Operator,
            draft: Draft,
        ) {
            self.change(tab, |form| {
                let root = form.root().id;
                condition(form, root, field, op, draft)
            });
        }

        /// Twenty orders with a status and a total.
        pub(in crate::app::front::firestore::tests) fn with_orders() -> Self {
            let rig = Self::new();
            for at in 0..20 {
                let status = if at % 2 == 0 { "paid" } else { "open" };
                rig.put(
                    &format!("orders/o{at:02}"),
                    json!({"status": {"stringValue": status},
                    "total": {"integerValue": (at * 10).to_string()},
                    "to": {"mapValue": {"fields": {"city": {"stringValue": "Oslo"}}}}}),
                );
            }
            rig
        }
    }

    #[test]
    fn every_operator_makes_a_condition() {
        covers!("FS-040");
        for operator in Operator::ALL {
            let mut builder = builder();
            builder.change(|form| {
                let root = form.root().id;
                let id = condition(form, root, "tags", operator, Draft::Null);
                if operator.takes_list() {
                    form.set_draft(id, Draft::Array(vec![text("vip"), whole(3)]));
                } else {
                    form.set_draft(id, text("vip"));
                }
            });
            let written = json_of(&query(&builder));
            let filter = &written["structuredQuery"]["where"];
            let is_unary = filter.get("unaryFilter").is_some();
            assert_eq!(is_unary, !operator.takes_value(), "{written}");
        }
    }

    /// The conditions of `builder` as the JSON writes them: field, operator and value.
    fn compared(builder: &Builder) -> Vec<String> {
        fn of(filter: &serde_json::Value, out: &mut Vec<String>) {
            if let Some(inner) = filter["compositeFilter"]["filters"].as_array() {
                inner.iter().for_each(|it| of(it, out));
                return;
            }
            let one = &filter["fieldFilter"];
            let value = one["value"].to_string().replace('"', "");
            let (field, op) = (&one["field"]["fieldPath"], &one["op"]);
            out.push(format!("{field} {op} {value}").replace('"', ""));
        }
        let mut out = Vec::new();
        of(
            &json_of(&query(builder))["structuredQuery"]["where"],
            &mut out,
        );
        out
    }

    #[test]
    fn starts_with_and_between_are_written_as_two_conditions() {
        covers!("FS-206", "FS-050");
        let mut builder = builder();
        let (starts, range) = builder.change(|form| {
            let root = form.root().id;
            let starts = condition(form, root, "status", Operator::StartsWith, text("pa"));
            let range = condition(form, root, "total", Operator::Between, whole(10));
            (starts, range)
        });
        // The end is still to be entered, and that is said at the condition.
        builder.change(|form| form.set_until(range, Draft::Integer(String::new())));
        let missing = checked(&builder);
        assert_eq!(missing.at(At::Value(range)).count(), 1);
        assert!(missing.runnable().is_none());
        builder.change(|form| form.set_until(range, whole(30)));
        let all = [
            "status GREATER_THAN_OR_EQUAL {stringValue:pa}",
            "status LESS_THAN {stringValue:pb}",
            "total GREATER_THAN_OR_EQUAL {integerValue:10}",
            "total LESS_THAN_OR_EQUAL {integerValue:30}",
        ];
        assert_eq!(compared(&builder), all);
        // In a group of alternatives the two of a range belong together.
        builder.change(|form| form.set_group(form.root().id, GroupOperator::Or));
        let written = json_of(&query(&builder));
        let filters = &written["structuredQuery"]["where"]["compositeFilter"]["filters"];
        assert_eq!(filters.as_array().unwrap().len(), 2);
        assert_eq!(filters[0]["compositeFilter"]["op"], "AND");
        // The JSON shows what is sent, and the parts read it as that.
        builder.set_mode(Mode::Json, Edition::Standard);
        assert!(builder.text().contains("GREATER_THAN_OR_EQUAL"));
        builder.set_mode(Mode::Parts, Edition::Standard);
        assert_eq!(builder.form().conditions().len(), 4);
        assert!(starts != range);
    }

    #[test]
    fn a_problem_after_a_range_stands_at_its_own_condition() {
        covers!("FS-206", "FS-048");
        let mut builder = builder();
        let last = builder.change(|form| {
            let root = form.root().id;
            condition(form, root, "status", Operator::StartsWith, text("pa"));
            let many = (0..31).map(whole).collect();
            condition(form, root, "total", IN, Draft::Array(many))
        });
        assert!(checked(&builder).at(At::Value(last)).next().is_some());
    }

    #[test]
    fn only_a_text_is_compared_by_its_start_and_an_id_by_its_range() {
        covers!("FS-206");
        let mut builder = builder();
        let id = builder.change(|form| {
            let root = form.root().id;
            condition(form, root, "total", EQUAL, whole(7))
        });
        builder.change(|form| form.set_operator(id, Operator::StartsWith));
        assert_eq!(compared(&builder).len(), 2);
        builder.change(|form| form.set_field(id, "__name__"));
        assert!(checked(&builder).runnable().is_none());
        builder.change(|form| {
            form.set_operator(id, Operator::Between);
            form.set_draft(id, text("o01"));
            form.set_until(id, text("o05"));
        });
        let written = compared(&builder);
        assert!(written[1].contains("/orders/o05"), "{written:?}");
        // What is asked for later has no start to be read now.
        builder.change(|form| {
            form.set_field(id, "status");
            form.set_operator(id, EQUAL);
            form.ask_for(id);
            form.set_operator(id, Operator::StartsWith);
        });
        assert!(builder.form().conditions()[0].compared.draft().is_some());
        assert!(query(&builder).parameters.is_empty());
    }

    #[test]
    fn a_start_and_an_end_are_entered_by_hand_for_each_order() {
        covers!("FS-050");
        let mut builder = builder();
        let first = builder.change(|form| {
            assert_eq!(
                form.add_cursor_value(false, None, &this()),
                None,
                "no order"
            );
            let id = form.add_order();
            form.set_text(id, "total");
            let id = form.add_order();
            form.set_text(id, "__name__");
            form.add_cursor_value(false, Some(Kind::Integer), &this())
                .unwrap()
        });
        assert_eq!(checked(&builder).at(At::Value(first)).count(), 1, "missing");
        let end = builder.change(|form| {
            form.set_cursor_draft(first, whole(50));
            form.set_before(false, false);
            let id = form
                .add_cursor_value(false, Some(Kind::Integer), &this())
                .unwrap();
            form.set_cursor_draft(id, text("o05"));
            assert_eq!(
                form.add_cursor_value(false, None, &this()),
                None,
                "no third"
            );
            form.add_cursor_value(true, Some(Kind::Integer), &this())
                .unwrap()
        });
        builder.change(|form| form.set_cursor_draft(end, whole(90)));
        let written = json_of(&query(&builder))["structuredQuery"].clone();
        assert_eq!(
            written["startAt"]["values"][0],
            json!({"integerValue": "50"})
        );
        let name = &written["startAt"]["values"][1]["referenceValue"];
        assert!(name.as_str().unwrap().ends_with("/orders/o05"));
        assert_ne!(written["startAt"]["before"], json!(true));
        assert_ne!(written["endAt"]["before"], json!(true), "it ends at it");
        let same = Form::of(&query(&builder), &this(), 0);
        let mut again = builder.emptied();
        again.change(|form| *form = same);
        assert_eq!(json_of(&query(&again))["structuredQuery"], written);
        builder.change(|form| {
            assert_eq!(form.drop_cursor_value(false), Some(first));
            assert_eq!(form.drop_cursor_value(false), None);
            form.remove_cursor(true);
        });
        assert!(query(&builder).start_at.is_none() && query(&builder).end_at.is_none());
    }

    #[test]
    fn a_query_starts_after_a_document_in_the_order_that_is_sent() {
        covers!("FS-050");
        let mut rig = Rig::with_orders();
        let tab = rig.open("orders");
        rig.only(
            tab,
            "total",
            Operator::Compares(FieldOperator::GreaterThan),
            whole(20),
        );
        rig.read(Reading::Run(tab));
        rig.forget();
        let collection = rig.collection(tab);
        let row = collection.rows().get(1).unwrap().clone();
        let spot = Spot::database(&collection.spot().connection, "(default)");
        let spot = spot.at(format!("orders/{}", row.id));
        let after = collection
            .starting_after(&spot, &row, Edition::Standard)
            .unwrap();
        let written = json_of(&after)["structuredQuery"].clone();
        assert_eq!(written["orderBy"][0]["field"]["fieldPath"], "total");
        assert_eq!(written["orderBy"][1]["field"]["fieldPath"], "__name__");
        assert_eq!(written["startAt"]["values"].as_array().unwrap().len(), 2);
        collection.write_query(&after);
        assert_eq!(rig.sent(), 0, "it is run by the user");
        let before = rig.ids(tab);
        rig.read(Reading::Run(tab));
        assert_eq!(rig.ids(tab), before[2..]);
        // A field that was not read, or is not there, is no value to start at.
        let mut bare = (*row).clone();
        bare.fields = Map::default();
        let refused = rig
            .collection(tab)
            .starting_after(&spot, &bare, Edition::Standard);
        assert!(refused.unwrap_err().contains("lacks a field"));
    }

    #[test]
    fn an_operator_that_takes_a_list_keeps_what_was_typed() {
        covers!("FS-040");
        let mut form = Form::default();
        let root = form.root().id;
        let id = condition(&mut form, root, "status", EQUAL, text("paid"));
        let draft = |form: &Form| form.conditions()[0].compared.draft().unwrap().clone();
        form.set_operator(id, IN);
        assert_eq!(draft(&form), Draft::Array(vec![text("paid")]));
        form.set_operator(id, EQUAL);
        assert_eq!(draft(&form), text("paid"));
        // A type that the documents suggest never takes the place of what was typed.
        form.suggest_kind(id, Kind::Integer, &this());
        assert_eq!(draft(&form), text("paid"));
        form.set_draft(id, text(""));
        form.suggest_kind(id, Kind::Integer, &this());
        assert_eq!(draft(&form).kind(), Kind::Integer);
    }

    #[test]
    fn groups_nest_and_come_apart_and_keep_every_condition() {
        covers!("FS-042");
        let mut builder = builder();
        let innermost = builder.change(|form| {
            let (mut group, mut last) = (form.root().id, 0);
            for depth in 0..6 {
                let id = condition(form, group, "total", EQUAL, whole(depth));
                let _ = condition(form, group, "status", EQUAL, text("paid"));
                group = form.wrap(id).unwrap();
                last = id;
            }
            last
        });
        let filter = query(&builder).filter.unwrap();
        assert_eq!((filter.depth(), filter.conditions().len()), (7, 12));
        assert!(filter.has_or());

        let depth = |builder: &Builder| builder.form().place_of(innermost).unwrap().depth;
        assert_eq!(depth(&builder), 6);
        builder.change(|form| form.move_out(innermost));
        assert_eq!(depth(&builder), 5);
        assert_eq!(builder.form().conditions().len(), 12);
        let inner = match &builder.form().root().nodes[0] {
            Node::Group(group) => group.id,
            Node::Condition(_) => panic!("a group is first"),
        };
        builder.change(|form| form.unwrap_group(inner));
        assert_eq!(depth(&builder), 4);
        assert_eq!(builder.form().conditions().len(), 12);
    }

    #[test]
    fn a_part_moves_and_goes_and_leaves_no_empty_group() {
        covers!("FS-042");
        let mut form = Form::default();
        let root = form.root().id;
        let first = form.add_condition(root).unwrap();
        let inner = form.add_group(root).unwrap();
        let last = form.add_condition(root).unwrap();
        form.move_in(last);
        let ids = |form: &Form| form.conditions().iter().map(|it| it.id).collect::<Vec<_>>();
        assert_eq!(form.place_of(last).unwrap().depth, 1);
        form.shift(last, true);
        assert_eq!(ids(&form), [first, last, inner]);
        // What takes its place is where the focus goes.
        assert_eq!(form.remove(last), Some(inner));
        assert_eq!(form.remove(inner), Some(first));
        assert_eq!(form.root().nodes.len(), 1);
        assert_eq!(form.remove(first), None);
        assert!(form.is_plain());
    }

    #[test]
    fn a_part_that_is_missing_or_wrong_is_named_at_its_place() {
        covers!("FS-048");
        let mut builder = builder();
        let id = builder.change(|form| {
            let root = form.root().id;
            form.limit = String::from("0");
            form.add_condition(root).unwrap()
        });
        let seen = |builder: &Builder| {
            let checked = checked(builder);
            assert!(checked.runnable().is_none());
            let at = checked.problems.iter().map(|it| (it.at, it.severity));
            at.collect::<Vec<_>>()
        };
        let limit = (At::Limit, Severity::Wrong);
        assert_eq!(
            seen(&builder),
            [(At::Field(id), Severity::Missing), limit],
            "an empty text is a value"
        );
        builder.change(|form| {
            form.set_field(id, "a b");
            form.set_draft(id, Draft::Integer(String::from("x")));
        });
        let wrong = [
            (At::Field(id), Severity::Wrong),
            (At::Value(id), Severity::Wrong),
        ];
        assert_eq!(seen(&builder), [wrong[0], wrong[1], limit]);
        builder.change(|form| {
            form.limit.clear();
            form.set_field(id, "total");
            form.set_operator(id, IN);
            form.set_draft(id, Draft::Array((0..31).map(whole).collect()));
        });
        let problems = &checked(&builder).problems;
        let said = "The list has 31 values; in takes at most 30.";
        assert_eq!(
            (&*problems[0].message, problems[0].at),
            (said, At::Value(id))
        );
        // An Enterprise database is warned of, and may be asked.
        let enterprise = builder.checked(Edition::Enterprise);
        assert_eq!(enterprise.problems[0].severity, Severity::Warning);
        assert!(enterprise.runnable().is_some());
    }

    #[test]
    fn the_id_of_a_document_is_typed_as_an_id_and_sent_as_its_name() {
        covers!("FS-305");
        let mut builder = builder();
        let id = builder.change(|form| {
            let root = form.root().id;
            condition(form, root, "__name__", EQUAL, text("o1"))
        });
        let name = "projects/demo-project/databases/(default)/documents/orders/o1";
        let value = |builder: &Builder| {
            let written = json_of(&query(builder));
            written["structuredQuery"]["where"]["fieldFilter"]["value"]["referenceValue"].clone()
        };
        assert_eq!(value(&builder), name);
        // Read back, it is the ID again.
        let form = Form::of(&query(&builder), &this(), 0);
        assert!(form.conditions()[0].compared == Compared::Value(text("o1")));
        builder.change(|form| form.all_named = true);
        assert_eq!(checked(&builder).problems[0].at, At::Value(id));
        builder.change(|form| form.set_draft(id, text("users/ada/orders/o1")));
        assert!(
            value(&builder)
                .as_str()
                .unwrap()
                .ends_with("users/ada/orders/o1")
        );
    }

    #[test]
    fn the_json_and_the_parts_show_the_same_query() {
        covers!("FS-050");
        let mut builder = builder();
        builder.change(|form| {
            let root = form.root().id;
            let _ = condition(form, root, "status", EQUAL, text("paid"));
            let inner = form.add_group(root).unwrap();
            form.set_field(inner, "tags");
            form.set_operator(inner, IN);
            form.set_draft(inner, Draft::Array(vec![text("vip")]));
            let order = form.add_order();
            form.set_text(order, "total");
            form.set_direction(order, Direction::Descending);
            let field = form.add_field();
            form.set_text(field, "to.city");
            form.limit = String::from("50");
        });
        let written = query(&builder);
        builder.set_mode(Mode::Json, Edition::Standard);
        assert_eq!(builder.mode(), Mode::Json);
        assert_eq!(read_query(builder.text().as_bytes()).unwrap(), written);
        let changed = builder.text().replace("50", "20");
        builder.set_text(&changed);
        builder.set_mode(Mode::Parts, Edition::Standard);
        assert_eq!(builder.form().limit, "20");
        let again = query(&builder);
        assert_eq!((again.filter, again.limit), (written.filter, Some(20)));

        // A text that is no query stays, and says where.
        builder.set_mode(Mode::Json, Edition::Standard);
        builder.set_text("{\n  nothing");
        builder.set_mode(Mode::Parts, Edition::Standard);
        assert_eq!(builder.mode(), Mode::Json);
        let problem = &checked(&builder).problems[0];
        assert_eq!(problem.at, At::Text(Some(4)));
        assert!(problem.message.starts_with("Line 2, column 3"));
        assert!(builder.held_in(Edition::Standard).is_some());
    }

    #[test]
    fn a_pasted_query_takes_the_place_of_the_other_only_when_it_can_be_read() {
        covers!("FS-210");
        let mut builder = builder();
        builder.paste("{\"from\": [{\"collectionId\": \"orders\"}], \"limit\": 5}");
        assert_eq!(builder.form().limit, "5");
        builder.paste("{\"from\": [{\"collectionId\": \"orders\"}], \"limit\": 5, \"later\": 1}");
        assert_eq!(builder.form().limit, "5");
        assert_eq!(builder.refused().len(), 1);
        // One of another collection is shown as text, and is run there.
        builder.paste("{\"from\": [{\"collectionId\": \"users\"}]}");
        assert_eq!(builder.mode(), Mode::Json);
        let checked = checked(&builder);
        assert!(checked.runnable().is_none());
        assert_eq!(checked.elsewhere.as_ref().unwrap().path(), Some("users"));
    }

    #[test]
    fn fields_are_completed_from_what_is_loaded_and_nothing_is_sent() {
        // The ID of the document is offered as a field too.
        covers!("FS-305");
        let mut rig = Rig::with_orders();
        let tab = rig.open("orders");
        rig.forget();
        let known = rig.collection(tab).known_fields();
        let paths = |typed: &str| {
            let found = completions(&known, typed);
            found.into_iter().map(|it| it.path).collect::<Vec<_>>()
        };
        assert_eq!(paths("to"), Vec::<String>::new(), "it is typed whole");
        assert_eq!(paths("t"), ["to", "to.city", "total", "status"]);
        assert_eq!(paths("CIT"), ["to.city"]);
        assert_eq!(paths("name"), ["__name__"]);
        let total = known.iter().find(|it| it.path == "total").unwrap();
        assert_eq!(total.kind, Some(Kind::Integer));
        rig.settle();
        assert_eq!(rig.sent(), 0);
    }

    #[test]
    fn a_query_runs_when_asked_and_its_pages_are_read_on() {
        covers!("FS-044", "FS-052");
        let mut rig = Rig::with_orders();
        rig.set("behavior.firestore_page_size", 10);
        let tab = rig.open("orders");
        rig.forget();
        rig.only(
            tab,
            "total",
            Operator::Compares(FieldOperator::GreaterThanOrEqual),
            whole(50),
        );
        rig.settle();
        assert_eq!(rig.sent(), 0, "writing sends nothing");
        assert!(rig.collection(tab).is_changed(Edition::Standard));
        rig.read(Reading::Run(tab));
        assert_eq!(rig.sent(), 1);
        assert_eq!((rig.ids(tab).len(), rig.ids(tab)[0].as_str()), (10, "o05"));
        assert!(!rig.collection(tab).is_changed(Edition::Standard));
        rig.read(Reading::MoreInTab(tab));
        assert_eq!(rig.ids(tab).len(), 15);
        // A refresh reads the query again, not the collection, and not what was written since.
        rig.only(tab, "status", EQUAL, text("paid"));
        rig.read(Reading::Refresh(tab));
        assert_eq!(rig.ids(tab).len(), 15);
        rig.read(Reading::Run(tab));
        assert_eq!(
            rig.ids(tab),
            ["o06", "o08", "o10", "o12", "o14", "o16", "o18"]
        );
        assert_eq!(rig.collection(tab).more_rows(), More::None);
    }

    #[test]
    fn a_query_that_is_not_whole_is_not_sent() {
        covers!("FS-048");
        let mut rig = Rig::with_orders();
        let tab = rig.open("orders");
        rig.forget();
        rig.only(tab, "", EQUAL, text(""));
        rig.read(Reading::Run(tab));
        assert_eq!((rig.sent(), rig.ids(tab).len()), (0, 20));
    }

    #[test]
    fn a_late_answer_reaches_no_other_query_and_no_other_tab() {
        covers!("FS-052");
        let mut rig = Rig::with_orders();
        let tab = rig.open("orders");
        rig.only(tab, "status", EQUAL, text("paid"));
        rig.ask(Reading::Run(tab));
        // Another is run before the first has answered.
        rig.collection(tab).builder.clear();
        rig.only(tab, "status", EQUAL, text("open"));
        rig.read(Reading::Run(tab));
        assert_eq!((rig.ids(tab).len(), rig.ids(tab)[0].as_str()), (10, "o01"));

        rig.collection(tab).builder.clear();
        rig.ask(Reading::Run(tab));
        rig.read(Reading::Open(rig.root().at("orders/o01")));
        rig.read(Reading::Back(tab));
        rig.settle();
        // The tab was left, and its query with it.
        assert!(rig.front.firestore.collection(tab).is_none());
    }

    #[test]
    fn a_stopped_or_refused_query_keeps_what_was_there_and_says_so() {
        covers!("FS-052", "PRD-014");
        let mut rig = Rig::with_orders();
        let tab = rig.open("orders");
        rig.only(tab, "status", EQUAL, text("paid"));
        let says = |rig: &mut Rig| {
            let halted = rig.collection(tab).halted().unwrap();
            (halted.why, halted.report.message.contains("was not run"))
        };
        rig.ask(Reading::Run(tab));
        rig.read(Reading::Stop(tab));
        assert_eq!(
            (rig.ids(tab).len(), says(&mut rig)),
            (20, (Why::Stopped, true))
        );
        rig.mood(Mood::Invalid);
        rig.read(Reading::Again(tab));
        assert_eq!(
            (rig.ids(tab).len(), says(&mut rig)),
            (20, (Why::Refused, true))
        );
        assert!(rig.collection(tab).halted().unwrap().said.is_some());
        rig.mood(Mood::Answers);
        rig.read(Reading::Again(tab));
        assert_eq!((rig.ids(tab).len(), rig.why(tab)), (10, None));
    }

    #[test]
    fn a_stream_that_breaks_off_keeps_what_came() {
        covers!("FS-052");
        let mut rig = Rig::with_orders();
        let tab = rig.open("orders");
        rig.only(tab, "status", EQUAL, text("paid"));
        rig.mood(Mood::Breaks(3));
        rig.read(Reading::Run(tab));
        assert_eq!(rig.ids(tab), ["o00", "o02", "o04"]);
        assert_eq!(rig.why(tab), Some(Why::Refused));
        assert_ne!(rig.collection(tab).more_rows(), More::None);
    }

    #[test]
    fn documents_are_shown_as_they_arrive_and_stay_when_the_rest_is_stopped() {
        covers!("FS-052");
        let mut rig = Rig::with_orders();
        let tab = rig.open("orders");
        rig.ask(Reading::Run(tab));
        let collection = rig.collection(tab);
        let part = |id: &str| {
            let document = Document {
                path: DocumentPath::parse(&format!("orders/{id}")).unwrap(),
                fields: Map::new(),
                create_time: None,
                update_time: None,
            };
            let written = write_document(&document, &this(), Style::Compact);
            format!("{{\"document\": {written}}}")
        };
        collection.take_part(&part("one"));
        collection.show_arrived();
        assert_eq!(
            (collection.rows().len(), collection.is_loading()),
            (1, true)
        );
        collection.take_part(&part("two"));
        collection.show_arrived();
        collection.stop();
        let halted = collection.halted().unwrap();
        assert!(halted.report.message.contains("What arrived is shown"));
        assert_eq!(rig.ids(tab), ["one", "two"]);
        rig.read(Reading::Again(tab));
        assert_eq!((rig.ids(tab).len(), rig.why(tab)), (20, None));
    }

    #[test]
    fn a_projection_marks_the_documents_and_a_group_names_them_by_path() {
        // Documents that hold only some of their fields are not given for whole ones.
        covers!("PRD-014");
        let mut rig = Rig::with_orders();
        rig.put(
            "users/ada/orders/x1",
            json!({"total": {"integerValue": "7"}}),
        );
        let tab = rig.open("orders");
        rig.change(tab, |form| {
            let id = form.add_field();
            form.set_text(id, "total");
            form.all_named = true;
        });
        rig.read(Reading::Run(tab));
        let ids = rig.ids(tab);
        assert!(ids.contains(&String::from("users/ada/orders/x1")) && ids.len() == 21);
        let collection = rig.collection(tab);
        assert!(collection.is_partial() && collection.is_group());
        let last = collection.rows().len() - 1;
        let there = collection.spot_of(last).unwrap();
        assert_eq!(there.path(), Some("users/ada/orders/x1"));
        assert!(collection.rows().iter().all(|row| row.fields.len() == 1));
        rig.change(tab, |form| form.parent = String::from("users/ada"));
        rig.read(Reading::Run(tab));
        assert_eq!(rig.ids(tab), ["users/ada/orders/x1"]);

        // From a menu it runs in a tab of its own, and reads nothing else.
        rig.forget();
        rig.read(Reading::OpenGroup(rig.root().at("users/ada/orders")));
        let group = rig.front.firestore_tab().unwrap().0;
        assert_ne!(group, tab);
        assert_eq!((rig.ids(group).len(), rig.sent()), (21, 1));
    }

    #[test]
    fn a_query_of_another_place_runs_in_a_tab_of_its_own() {
        covers!("FS-303");
        let mut rig = Rig::with_users(3);
        let tab = rig.open("orders");
        let builder = &mut rig.collection(tab).builder;
        builder.paste("{\"from\": [{\"collectionId\": \"users\"}], \"limit\": 2}");
        rig.forget();
        rig.read(Reading::Run(tab));
        assert_eq!(rig.sent(), 0);
        rig.read(Reading::RunThere(tab));
        let (there, spot) = rig.front.firestore_tab().unwrap();
        assert_eq!(spot.path(), Some("users"));
        assert_eq!((rig.ids(there).len(), rig.sent()), (2, 1));
        assert_eq!(rig.collection(there).builder.form().limit, "2");
    }

    #[test]
    fn a_large_query_asks_first_and_reads_nothing_when_declined() {
        covers!("PRD-015");
        let mut rig = Rig::with_orders();
        let tab = rig.open("orders");
        rig.set("safety.large_read_items", 1);
        rig.only(tab, "status", EQUAL, text("paid"));
        rig.forget();
        rig.read(Reading::Run(tab));
        assert!(rig.front.firestore.question(Some(tab)).is_some());
        rig.no(tab);
        assert_eq!((rig.sent(), rig.ids(tab).len()), (0, 20));
        assert_eq!(rig.why(tab), Some(Why::Declined));
    }

    #[test]
    fn what_the_query_does_is_said_before_it_runs() {
        covers!("FS-209");
        let mut builder = builder();
        builder.change(|form| {
            let root = form.root().id;
            let more = Operator::Compares(FieldOperator::GreaterThan);
            let _ = condition(form, root, "total", more, whole(1));
            let order = form.add_order();
            form.set_text(order, "status");
            form.offset = String::from("5");
        });
        let notes = checked(&builder).notes(Edition::Standard);
        assert!(notes[0].contains("without the field status"));
        assert!(notes[1].contains("total, __name__, ascending"));
        assert!(notes[2].contains("billed"));
        let short = in_short(&query(&builder)).unwrap();
        assert_eq!(short, "1 condition · ordered by status · after skipping 5");
    }

    #[test]
    fn a_value_that_the_query_asks_for_is_asked_before_anything_is_sent() {
        covers!("FS-057");
        let mut rig = Rig::with_orders();
        let tab = rig.open("orders");
        let asks = json!({"firecraft": "query", "formatVersion": 1, "parent": "",
        "parameters": [{"name": "s", "type": "stringValue", "whenEmpty": "error"}],
        "structuredQuery": {"from": [{"collectionId": "orders"}], "where": {"fieldFilter": {
            "field": {"fieldPath": "status"}, "op": "EQUAL", "value": {"$parameter": "s"}}}}});
        rig.collection(tab).builder.paste(&asks.to_string());
        rig.forget();
        rig.read(Reading::Run(tab));
        assert_eq!(rig.sent(), 0, "the value is missing");
        rig.read(Reading::Settle(true));
        let asking = rig.front.firestore.asking.as_mut().unwrap();
        assert!(asking.answers()[0].problem.is_some());
        asking.set(0, text("open"));
        assert_eq!(rig.sent(), 0);
        rig.read(Reading::Settle(true));
        assert!(rig.front.firestore.asking.is_none());
        assert_eq!((rig.ids(tab).len(), rig.sent()), (10, 1));
    }

    #[test]
    fn a_cursor_keeps_the_values_of_the_orders_before_a_change() {
        // The JSON shows what the change of an order in the parts did to it.
        covers!("FS-050");
        let mut builder = builder();
        let value = |number: &str| json!({"integerValue": number});
        let order = |field: &str| json!({"field": {"fieldPath": field}});
        builder.paste(
            &json!({"from": [{"collectionId": "orders"}], "orderBy": [order("a"), order("b")],
            "startAt": {"values": [value("1"), value("2")], "before": true}})
            .to_string(),
        );
        let second = builder.form().orders[1].field.id;
        let kept = |builder: &Builder| builder.form().start_at.as_ref().map(|it| it.values.len());
        assert_eq!(
            (kept(&builder), builder.form().cursors_cut()),
            (Some(2), false)
        );
        builder.change(|form| form.set_direction(second, Direction::Descending));
        assert_eq!(
            (kept(&builder), builder.form().cursors_cut()),
            (Some(1), true)
        );
        let start = |builder: &Builder| {
            json_of(&query(builder))["structuredQuery"]["startAt"]["values"].clone()
        };
        assert_eq!(start(&builder), json!([value("1")]));
        builder.change(|form| form.shift_order(second, true));
        assert_eq!(kept(&builder), None);
        assert!(start(&builder).is_null());
    }

    impl Rig {
        /// Answers what is asked for with `texts`, where `before` stood, and goes on.
        fn answers(&mut self, texts: &[&str], before: &[&str]) {
            let asking = self.front.firestore.asking.as_mut().unwrap();
            let stood: Vec<_> = asking
                .answers()
                .iter()
                .map(|it| it.draft().clone())
                .collect();
            assert_eq!(stood, before.iter().map(|it| text(it)).collect::<Vec<_>>());
            for (at, answer) in texts.iter().enumerate() {
                asking.set(at, text(answer));
            }
            self.read(Reading::Settle(true));
        }
    }

    /// The query JSON of `collection` with one condition for each of `asked`, on the value `s`.
    fn asking(parent: &str, collection: &str, asked: &[&str], when_empty: &str) -> String {
        let conditions = asked.iter().map(|field| {
            json!({"fieldFilter": {"field": {"fieldPath": field}, "op": "EQUAL",
            "value": {"$parameter": "s"}}})
        });
        let conditions: Vec<_> = conditions.collect();
        let mut query = json!({"from": [{"collectionId": collection}], "limit": 5});
        if !conditions.is_empty() {
            query["where"] = json!({"compositeFilter": {"op": "AND", "filters": conditions}});
        }
        let parameters = if asked.is_empty() {
            json!([])
        } else {
            json!([{"name": "s", "type": "stringValue", "whenEmpty": when_empty}])
        };
        json!({"firecraft": "query", "formatVersion": 1, "parent": parent,
        "parameters": parameters, "structuredQuery": query})
        .to_string()
    }

    #[test]
    fn a_path_that_is_asked_for_never_becomes_the_collection_of_the_tab() {
        covers!("FS-050", "FS-210", "FS-057");
        let mut rig = Rig::with_orders();
        let tab = rig.open("orders");
        let asks = asking("users/{uid}", "invoices", &[], "");
        for (database, asks) in [
            ("(default)", asks.clone()),
            (
                "other",
                asks.replace(
                    "\"formatVersion\"",
                    "\"database\": \"other\", \"formatVersion\"",
                ),
            ),
        ] {
            rig.read(Reading::Open(rig.root().at("orders")));
            rig.forget();
            let builder = &mut rig.collection(tab).builder;
            builder.paste(&asks);
            assert_eq!(builder.mode(), Mode::Json);
            assert!(builder.text().contains("invoices") && builder.text().contains("users/{uid}"));
            assert!(builder.held_in(Edition::Standard).is_some());
            builder.set_mode(Mode::Parts, Edition::Standard);
            assert_eq!(builder.mode(), Mode::Json);
            rig.read(Reading::Run(tab));
            assert_eq!(rig.sent(), 0);
            // What is answered names the collection that is read, in the database of the query.
            rig.answers(&["ada"], &[""]);
            let (there, spot) = rig.front.firestore_tab().unwrap();
            assert_ne!(there, tab);
            assert_eq!(
                (spot.path(), spot.database.as_str()),
                (Some("users/ada/invoices"), database)
            );
        }
    }

    #[test]
    fn an_answer_stays_when_the_query_is_shown_as_json_or_filtered_on_the_server() {
        covers!("FS-057", "FS-053");
        let mut rig = Rig::with_orders();
        let mut tab = rig.open("orders");
        for when_empty in ["dropCondition", "error"] {
            let builder = &mut rig.collection(tab).builder;
            builder.paste(&asking("", "orders", &["status"], when_empty));
            builder.change(|form| form.limit.clear());
            rig.read(Reading::Run(tab));
            rig.answers(&["open"], &[""]);
            assert_eq!(rig.ids(tab).len(), 10, "{when_empty}");
            let builder = &mut rig.collection(tab).builder;
            builder.set_mode(Mode::Json, Edition::Standard);
            builder.set_mode(Mode::Parts, Edition::Standard);
            rig.read(Reading::Run(tab));
            rig.answers(&["open"], &["open"]);
            assert_eq!(rig.ids(tab).len(), 10, "{when_empty}");
            rig.filter(tab, |filter| {
                filter.conditions_mut().change(|form| {
                    let root = form.root().id;
                    let above = Operator::Compares(FieldOperator::GreaterThan);
                    condition(form, root, "total", above, whole(100));
                });
            });
            rig.read(Reading::RunFilter(tab));
            rig.answers(&["open"], &["open"]);
            assert_eq!(rig.ids(tab), ["o11", "o13", "o15", "o17", "o19"]);
            // Forgotten, so that the next one begins with nothing answered.
            rig.act(Action::CloseTab(tab));
            tab = rig.open("orders");
        }
    }

    #[test]
    fn a_value_that_is_asked_for_twice_is_one_and_goes_with_its_last_condition() {
        covers!("FS-057");
        let mut rig = Rig::with_orders();
        let tab = rig.open("orders");
        let twice = asking("", "orders", &["status", "other"], "error");
        rig.collection(tab).builder.paste(&twice);
        rig.read(Reading::Run(tab));
        rig.answers(&["open"], &[""]);
        assert_eq!((rig.ids(tab).len(), rig.why(tab)), (0, None));
        let ids_of = |builder: &Builder| {
            let conditions = builder.form().conditions();
            conditions.iter().map(|it| it.id).collect::<Vec<_>>()
        };
        // An operator that takes no value asks for none.
        let builder = &mut rig.collection(tab).builder;
        for id in ids_of(builder) {
            let is_null = Operator::Is(UnaryOperator::IsNull);
            builder.change(|form| form.set_operator(id, is_null));
        }
        assert!(query(builder).parameters.is_empty());
        // A declaration that nothing uses would be refused by the engine.
        builder.paste(&twice);
        let ids = ids_of(builder);
        builder.change(|form| form.remove(ids[0]));
        assert_eq!(query(builder).parameters.len(), 1);
        builder.change(|form| form.remove(ids[1]));
        assert!(query(builder).parameters.is_empty());
        rig.read(Reading::Run(tab));
        assert_eq!((rig.ids(tab).len(), rig.why(tab)), (5, None));
    }

    #[test]
    fn a_tab_whose_query_waits_for_an_answer_reads_nothing_when_refreshed() {
        covers!("FS-057", "FS-303");
        let mut rig = Rig::with_orders();
        rig.put("users/ada", json!({}));
        let tab = rig.open("orders");
        let builder = &mut rig.collection(tab).builder;
        builder.paste(&asking("", "users", &["status"], "error"));
        rig.forget();
        rig.read(Reading::RunThere(tab));
        let there = rig.front.firestore_tab().unwrap().0;
        assert_ne!(there, tab);
        rig.read(Reading::Settle(false));
        rig.read(Reading::Refresh(there));
        assert_eq!(rig.sent(), 0);
        rig.answers(&["paid"], &[""]);
        assert_eq!((rig.sent(), rig.ids(there).len()), (1, 0));
    }

    #[test]
    fn a_declaration_that_nothing_uses_is_no_part_of_the_json_query_either() {
        covers!("FS-050");
        let mut builder = builder();
        let unused = asking("", "orders", &["status"], "error")
            .replace("{\"$parameter\":\"s\"}", "{\"stringValue\":\"paid\"}");
        builder.paste("{\"from\": [{\"collectionId\": \"orders\"}]}");
        builder.set_mode(Mode::Json, Edition::Standard);
        builder.set_text(&unused);
        assert!(builder.text().contains("whenEmpty"));
        assert!(query(&builder).parameters.is_empty());
    }

    #[test]
    fn a_space_in_an_id_is_a_part_of_it() {
        covers!("FS-305");
        let mut builder = builder();
        let id = builder.change(|form| {
            let root = form.root().id;
            condition(form, root, "__name__", EQUAL, text(" o1 "))
        });
        assert!(
            json_of(&query(&builder))
                .to_string()
                .contains("/orders/ o1 \"")
        );
        let checked = checked(&builder);
        let noted = checked.at(At::Value(id)).next().unwrap();
        assert_eq!(noted.severity, Severity::Warning);
    }

    #[test]
    fn a_first_read_that_was_refused_is_repeated_as_it_was_asked_for() {
        covers!("FS-303");
        let mut rig = Rig::with_orders();
        rig.put("users/ada/orders/x1", json!({}));
        rig.mood(Mood::Invalid);
        rig.read(Reading::OpenGroup(rig.root().at("users/ada/orders")));
        let group = rig.front.firestore_tab().unwrap().0;
        assert_eq!(rig.why(group), Some(Why::Refused));
        rig.mood(Mood::Answers);
        rig.read(Reading::Refresh(group));
        assert_eq!(rig.ids(group).len(), 21);
        assert!(rig.collection(group).is_group());
    }

    #[test]
    fn no_debug_form_shows_a_query() {
        covers!("SEC-091");
        let mut rig = Rig::with_orders();
        let tab = rig.open("orders");
        rig.only(tab, SECRET, EQUAL, text(SECRET));
        let collection = rig.collection(tab);
        let form = format!(
            "{:?}{:?}{:?}{:?}",
            collection,
            collection.builder,
            collection.builder.form(),
            collection.builder.checked(Edition::Standard)
        );
        assert!(!form.contains(SECRET), "{form}");
        let unary = Operator::Is(UnaryOperator::IsNull);
        assert!(!unary.takes_value() && GroupOperator::And != GroupOperator::Or);
    }

    #[test]
    fn totals_are_calculated_when_asked_and_apart_from_the_documents() {
        covers!("FS-047");
        let mut rig = Rig::with_orders();
        let tab = rig.open("orders");
        rig.only(tab, "status", EQUAL, text("paid"));
        rig.read(Reading::Run(tab));
        for function in Function::ALL {
            rig.change(tab, |form| {
                let id = form.add_aggregation();
                form.set_function(id, function);
                form.set_text(id, "total");
            });
        }
        // They change nothing that the documents were asked for.
        assert!(!rig.collection(tab).is_changed(Edition::Standard));
        assert!(rig.collection(tab).totals().shown().is_none());
        rig.read(Reading::Calculate(tab));
        let shown = rig.collection(tab).totals().shown().cloned().unwrap();
        let this = rig.collection(tab).this().clone();
        let as_shown = |settings: &DisplaySettings| -> Vec<(String, String, bool)> {
            let show = ShowContext {
                settings,
                this: &this,
                system: None,
            };
            let results = shown.results.iter();
            let results = results.map(|(name, total)| (name.clone(), total.shown(&show)));
            results
                .map(|(name, (text, about))| (name, text, about.is_some()))
                .collect()
        };
        let of = |name: &str, text: &str, marked| (name.to_owned(), text.to_owned(), marked);
        assert_eq!(
            as_shown(&DisplaySettings::default()),
            [
                of("Count", "10", false),
                of("Sum of total", "900", false),
                of("Average of total", "90.0", false),
            ]
        );
        // They are values of the data, and are shown as the views show those.
        let mut large = shown.clone();
        large.results = vec![
            ("Count".to_owned(), Total::Count(1_234)),
            ("Sum".to_owned(), Total::Value(Value::Integer(12_345))),
            ("Average".to_owned(), Total::Value(Value::Double(1_234.567))),
            ("Average".to_owned(), Total::None),
        ];
        let settings = DisplaySettings {
            number_grouping: true,
            fraction_digits: FractionDigits::Fixed(1),
            ..DisplaySettings::default()
        };
        let show = ShowContext {
            settings: &settings,
            this: &this,
            system: None,
        };
        let results = large.results.iter().map(|(_, total)| total.shown(&show));
        let texts: Vec<_> = results
            .map(|(text, about)| (text, about.is_some()))
            .collect();
        let of = |text: &str, marked| (text.to_owned(), marked);
        assert_eq!(
            texts,
            [
                of(&number(1_234), false),
                of("12,345", false),
                of("1,234.6", true),
                of("none: no value is a number", false),
            ]
        );
        assert_eq!(shown.of.as_deref(), Some("1 condition"));
        assert_eq!(rig.ids(tab).len(), 10);
        // The documents are still read when the query calculates something too.
        rig.read(Reading::Run(tab));
        assert_eq!((rig.ids(tab).len(), rig.why(tab)), (10, None));
        // They are of the query they were calculated of, and of no other that is run.
        assert!(rig.collection(tab).totals_are_of_the_rows());
        rig.change(tab, |form| {
            let id = form.add_field();
            form.set_text(id, "total");
        });
        rig.read(Reading::Run(tab));
        assert!(rig.collection(tab).totals_are_of_the_rows());
        rig.collection(tab).builder.clear();
        rig.only(tab, "total", EQUAL, whole(10));
        rig.read(Reading::Run(tab));
        assert_eq!(rig.ids(tab), ["o01"]);
        assert!(!rig.collection(tab).totals_are_of_the_rows());
        rig.read(Reading::HideTotals(tab));
        assert!(rig.collection(tab).totals().shown().is_none());
        // A count may stop before the end, and says so.
        let up_to = json!({"firecraft": "query", "formatVersion": 1, "parent": "",
        "structuredQuery": {"from": [{"collectionId": "orders"}]},
        "aggregations": [{"count": {"upTo": "3"}}]});
        rig.collection(tab).builder.paste(&up_to.to_string());
        assert!(rig.collection(tab).builder.refused().is_empty());
        assert_eq!(query(&rig.collection(tab).builder).aggregations.len(), 1);
        rig.read(Reading::Calculate(tab));
        let why = rig
            .collection(tab)
            .totals()
            .halted()
            .map(|it| it.report.message.clone());
        assert_eq!(why, None);
        let shown = rig.collection(tab).totals().shown().cloned().unwrap();
        assert_eq!(shown.results[0].0, "Count, up to 3");
    }

    #[test]
    fn a_sixth_total_and_one_without_a_field_are_refused_before_sending() {
        covers!("FS-047");
        let mut builder = builder();
        let id = builder.change(Form::add_aggregation);
        builder.change(|form| form.set_function(id, Function::Sum));
        let missing = checked(&builder);
        assert!(missing.at(At::Field(id)).next().is_some());
        assert!(missing.runnable().is_none());
        builder.change(|form| form.set_function(id, Function::Count));
        for _ in 0..4 {
            builder.change(Form::add_aggregation);
        }
        assert_eq!(query(&builder).aggregations.len(), 5);
        builder.change(Form::add_aggregation);
        assert!(checked(&builder).runnable().is_none());
        builder.change(|form| form.remove_field(id));
        assert!(checked(&builder).runnable().is_some());
    }

    #[test]
    fn a_total_that_is_stopped_or_refused_says_so_and_can_be_tried_again() {
        covers!("FS-047");
        let mut rig = Rig::with_orders();
        let tab = rig.open("orders");
        rig.change(tab, Form::add_aggregation);
        rig.ask(Reading::Calculate(tab));
        assert!(rig.collection(tab).totals().is_running());
        rig.read(Reading::StopCalculating(tab));
        let why = |rig: &mut Rig| rig.collection(tab).totals().halted().map(|it| it.why);
        assert_eq!(why(&mut rig), Some(Why::Stopped));
        assert!(rig.collection(tab).totals().shown().is_none());
        rig.mood(Mood::Invalid);
        rig.read(Reading::CalculateAgain(tab));
        assert_eq!(why(&mut rig), Some(Why::Refused));
        let said = rig.collection(tab).totals().halted().unwrap().said.clone();
        assert!(said.unwrap().contains("The request was refused."));
        // The documents keep their own state.
        assert_eq!((rig.ids(tab).len(), rig.why(tab)), (20, None));
        rig.mood(Mood::Answers);
        rig.read(Reading::CalculateAgain(tab));
        let shown = rig.collection(tab).totals().shown().cloned().unwrap();
        assert_eq!(shown.count_shown().as_deref(), Some("20"));
    }

    #[test]
    fn the_index_of_a_refusal_is_read_and_written_as_a_list() {
        covers!("FS-051");
        let part = json!({"refusal": {"message": {"shown": "Needs an index."}, "index": {
        "collection_id": "orders", "scope": "collection_group", "fields": [
            {"field": "status", "mode": "ascending"},
            {"field": "tags", "mode": "array_contains"},
            {"field": "total", "mode": "descending"}]}}});
        let refusal = refusal_in(&part_of(&part.to_string()).unwrap()).unwrap();
        assert_eq!(refusal.said.as_deref(), Some("Needs an index."));
        let index = refusal.index.unwrap();
        assert_eq!(
            index.text(),
            "Collection group orders\nstatus: ascending\ntags: array\ntotal: descending"
        );
        assert!(!format!("{index:?}").contains("status"));
        assert!(refusal_in(&part_of("{\"document\": {}}").unwrap()).is_none());
    }

    impl Rig {
        fn filter<T>(&mut self, tab: TabId, how: impl FnOnce(&mut LocalFilter) -> T) -> T {
            let (settings, system) = self.front.display();
            let display = (settings, SystemTime::new(system.port()));
            let collection = self.collection(tab);
            collection.change_filter(how, display, Edition::Standard)
        }

        /// The IDs of the rows as they are shown.
        fn shown(&mut self, tab: TabId) -> Vec<String> {
            let collection = self.collection(tab);
            let rows = collection.rows();
            let shown = collection.order().iter();
            shown.map(|at| rows.get(at).unwrap().id.clone()).collect()
        }
    }

    #[test]
    fn the_local_filter_sends_nothing_and_shows_what_passes() {
        covers!("FS-053");
        let mut rig = Rig::with_orders();
        let tab = rig.open("orders");
        rig.collection(tab).select([0, 1], Some(1));
        let sent = rig.sent();
        rig.filter(tab, |filter| {
            filter.conditions_mut().change(|form| {
                let root = form.root().id;
                condition(form, root, "status", EQUAL, text("paid"));
                let above = Operator::Compares(FieldOperator::GreaterThan);
                condition(
                    form,
                    root,
                    "total",
                    above,
                    Draft::Double("139.5".to_owned()),
                );
            });
        });
        assert_eq!(rig.shown(tab), ["o14", "o16", "o18"]);
        let collection = rig.collection(tab);
        assert_eq!(
            collection.filtered().as_deref(),
            Some("3 of 20 loaded rows")
        );
        // What is not shown is not selected either, and the JSON leaves it out.
        assert!(collection.selected().is_empty() && collection.current().is_none());
        collection.write_json();
        let text = collection.json_text();
        let documents = text.lines().filter(|line| line.starts_with("  \""));
        assert_eq!(documents.count(), 3);
        // The text of what a value is shown as, in any case.
        rig.filter(tab, |filter| {
            filter.clear();
            filter.set_text("PAID");
        });
        assert_eq!(rig.shown(tab).len(), 10);
        rig.filter(tab, |filter| filter.set_text("o07"));
        assert_eq!(rig.shown(tab), ["o07"]);
        // It stays over what is read anew.
        let read = rig.sent();
        assert_eq!(read, sent, "filtering sent something");
        rig.read(Reading::Refresh(tab));
        assert_eq!(rig.shown(tab), ["o07"]);
        rig.filter(tab, LocalFilter::clear);
        assert_eq!(
            (rig.shown(tab).len(), rig.collection(tab).filtered()),
            (20, None)
        );
    }

    #[test]
    fn a_filter_may_ask_what_a_query_cannot_and_says_why_it_cannot_be_run() {
        covers!("FS-053");
        let mut rig = Rig::with_orders();
        let tab = rig.open("orders");
        let refused = |rig: &mut Rig| rig.collection(tab).with_filter(Edition::Standard).err();
        assert!(refused(&mut rig).unwrap().contains("Add a condition"));
        // Two lists of alternatives with more than 30 together: only the server has a limit.
        let many = |of: &str| Draft::Array((0..8).map(|at| text(&format!("{of}{at}"))).collect());
        let ids = rig.filter(tab, |filter| {
            filter.conditions_mut().change(|form| {
                let root = form.root().id;
                [
                    condition(form, root, "status", IN, many("a")),
                    condition(form, root, "total", IN, many("b")),
                ]
            })
        });
        assert!(!rig.collection(tab).filter().is_unfinished());
        assert_eq!(rig.shown(tab).len(), 0);
        assert!(refused(&mut rig).is_some());
        // A condition that is not whole applies to nothing.
        rig.filter(tab, |filter| {
            filter.conditions_mut().change(|form| {
                form.remove(ids[1]);
                form.set_field(ids[0], "");
            });
        });
        assert!(rig.collection(tab).filter().is_unfinished());
        assert_eq!(rig.shown(tab).len(), 20);
        assert!(refused(&mut rig).unwrap().contains("Finish the parts"));
        rig.filter(tab, |filter| {
            filter.clear();
            filter.set_text("paid");
        });
        assert!(refused(&mut rig).unwrap().contains("cannot search"));
    }

    #[test]
    fn a_filter_says_which_fields_were_not_asked_for() {
        covers!("FS-053", "PRD-014");
        let mut rig = Rig::with_orders();
        let tab = rig.open("orders");
        rig.change(tab, |form| {
            let id = form.add_field();
            form.set_text(id, "to");
        });
        rig.read(Reading::Run(tab));
        rig.filter(tab, |filter| {
            filter.conditions_mut().change(|form| {
                let root = form.root().id;
                condition(form, root, "to.city", EQUAL, text("Oslo"));
                condition(form, root, "__name__", EQUAL, text("o01"));
            });
        });
        assert!(rig.collection(tab).filter_misses().is_empty());
        rig.change(tab, |form| {
            let id = form.fields[0].id;
            form.set_text(id, "to.city");
        });
        rig.read(Reading::Run(tab));
        rig.filter(tab, |filter| {
            filter.clear();
            filter.conditions_mut().change(|form| {
                let root = form.root().id;
                let there = Operator::Is(UnaryOperator::IsNotNull);
                condition(form, root, "to", there, text(""));
            });
        });
        assert_eq!(rig.shown(tab).len(), 20);
        assert!(rig.collection(tab).filter_misses().is_empty());
        // The map as a whole cannot be compared when only a part of it was read.
        rig.filter(tab, |filter| {
            filter.clear();
            filter.conditions_mut().change(|form| {
                let root = form.root().id;
                condition(form, root, "to", EQUAL, text("Oslo"));
            });
        });
        assert_eq!(rig.collection(tab).filter_misses(), ["to"]);
        rig.filter(tab, |filter| {
            filter.clear();
            filter.conditions_mut().change(|form| {
                let root = form.root().id;
                condition(form, root, "__name__", EQUAL, text("o01"));
            });
        });
        assert_eq!(rig.shown(tab), ["o01"]);
        rig.filter(tab, |filter| {
            filter.conditions_mut().change(|form| {
                let root = form.root().id;
                condition(form, root, "status", EQUAL, text("paid"));
            });
        });
        assert_eq!(rig.collection(tab).filter_misses(), ["status"]);
    }

    #[test]
    fn a_filter_is_added_to_the_query_and_run_on_the_server() {
        covers!("FS-053");
        let mut rig = Rig::with_orders();
        let tab = rig.open("orders");
        rig.only(tab, "status", EQUAL, text("paid"));
        rig.read(Reading::Run(tab));
        rig.filter(tab, |filter| {
            filter.conditions_mut().change(|form| {
                let root = form.root().id;
                let above = Operator::Compares(FieldOperator::GreaterThan);
                condition(form, root, "total", above, whole(100));
            });
        });
        rig.read(Reading::RunFilter(tab));
        assert_eq!(rig.ids(tab), ["o12", "o14", "o16", "o18"]);
        let collection = rig.collection(tab);
        assert!(collection.filter().is_empty() && collection.filtered().is_none());
        assert_eq!(collection.query().unwrap().conditions().len(), 2);
        assert!(!collection.is_changed(Edition::Standard));
    }

    #[test]
    fn an_id_in_braces_is_an_id_and_no_wildcard() {
        covers!("FS-303");
        let spot = Spot::database("c", "(default)").at("users/{uid}/orders");
        let target = collection_at(&spot).unwrap();
        assert!(target.wildcards().is_empty());
        // Written so that it is read back as the ID.
        assert_eq!(target.parent_text(), "users/{{uid}}");
    }
}
