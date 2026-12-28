//! What becomes of the result of several targets when something changes around it: a document, a
//! connection, a run that did not come to an end, or a query below documents that it asks for.

#[cfg(test)]
mod a_result {
    use firecraft_engine::Caller;
    use firecraft_engine::commands::connections::{Remove, RemoveParams};
    use firecraft_engine::commands::query_history;
    use firecraft_engine::commands::settings::{
        Choice, ConnectionChoice, Export, ExportParams, FileSection, Import, ImportParams,
    };
    use firecraft_engine::commands::workspace_session::{Get, GetParams};
    use firecraft_model::firestore::Value;
    use firecraft_testkit::covers;
    use serde_json::json;

    use super::super::{Action, Found, Mood, Reading, Rig, TabId, Why, tab_name};
    use crate::app::front::firestore::Asker;
    use crate::app::front::firestore::many::Among;
    use crate::app::front::firestore::several::goal::Way;
    use crate::app::front::firestore::spot::Spot;
    use crate::app::front::firestore::writing::{Answer, WriteDeed};
    use crate::data_views::editors::Draft;
    use crate::data_views::rows::Marks;

    const DEFAULT: &str = "(default)";

    /// The result of `orders` in two databases of one connection.
    fn both(first: usize, second: usize) -> (Rig, TabId) {
        let (mut rig, tab) = two(first, second);
        let result = rig.run_on(tab, &[DEFAULT, "other"]);
        rig.forget();
        (rig, result)
    }

    fn two(first: usize, second: usize) -> (Rig, TabId) {
        let (mut rig, tab) = Rig::with_two_databases(first, second);
        let connection = rig.connection.clone();
        rig.knows_other(&connection);
        rig.forget();
        (rig, tab)
    }

    fn removed(rig: &mut Rig, id: &str, name: &str) {
        let engine = rig.engine.by(Caller::Interface);
        let params = RemoveParams {
            connection: id.to_owned(),
        };
        let _removing = engine.call_confirming::<Remove>(params, vec![name.to_owned()]);
        rig.settle();
    }

    fn runs(rig: &Rig) -> usize {
        let list = query_history::ListParams::default();
        rig.call::<query_history::List>(list).entries.len()
    }

    impl Rig {
        fn field(&self, result: TabId, row: usize, name: &str) -> Option<Value> {
            let shown = self.front.firestore.several(result).unwrap();
            shown.rows().get(row).unwrap().fields.get(name).cloned()
        }

        /// Changes the field `n` of the document at `path` in a tab of its own, and comes back.
        fn changes_n(&mut self, result: TabId, path: &str, text: &str) {
            let tab = self.open(path);
            let spot = self.root().at(path);
            let edit = self.edit(tab, &spot);
            self.types(edit, "n", Draft::String(text.to_owned()));
            self.send(edit);
            self.act(Action::ShowTab(result));
        }
    }

    fn string(text: &str) -> Option<Value> {
        Some(Value::String(text.to_owned()))
    }

    #[test]
    fn shows_what_was_changed_elsewhere_and_a_peek_agrees() {
        covers!("FS-012", "FS-140");
        let (mut rig, result) = both(3, 3);
        let loads = rig.result().loads();
        rig.changes_n(result, "orders/a0001", "new");
        assert_eq!(rig.field(result, 1, "n"), string("new"));
        assert_eq!(rig.rows_of().len(), 6);
        // The rows are the same ones, so that what is selected stays.
        assert_eq!(rig.result().loads(), loads);
        rig.forget();
        let spot = rig.root().at("orders/a0001");
        rig.read(Reading::Peek {
            spot,
            line: Some(0),
            told: false,
        });
        let peek = rig.front.firestore.peek().unwrap();
        let row = peek.shown_document().unwrap().row().unwrap();
        assert_eq!(row.fields.get("n").cloned(), string("new"));
        assert_eq!(rig.sent(), 0);
    }

    #[test]
    fn marks_a_document_that_is_deleted_and_has_it_again_where_it_was() {
        covers!("FS-012", "SEC-052", "FS-205");
        let (mut rig, result) = both(12, 3);
        let gone: Vec<Spot> = ["a0002", "a0004"]
            .map(|id| rig.root().at(format!("orders/{id}")))
            .to_vec();
        let there = rig.open("orders");
        rig.write(WriteDeed::Delete(
            there,
            gone.clone(),
            Among::Picked,
            0,
            None,
        ));
        rig.answer_sheet(Answer::Yes);
        rig.act(Action::ShowTab(result));
        assert!(rig.held("orders/a0002").is_none());
        assert_eq!(
            (rig.rows_of().len(), rig.result().lines()[0].loaded()),
            (13, 8)
        );
        let deleted = Marks {
            deleted: 2,
            unmatched: 0,
        };
        assert_eq!(rig.result().marks(), deleted);
        assert!(rig.result().count().starts_with("11 "));
        assert!(rig.result().rows().get(2).unwrap().is_deleted());
        let known = |rig: &Rig| rig.front.firestore.known_in(result, None, &gone[0]);
        assert!(known(&rig).is_none(), "no peek shows it from memory");
        // The rows after it are still those of their own target.
        assert_eq!(&*rig.result().spot_of(9).unwrap().database, "(default)");
        assert_eq!(&*rig.result().spot_of(10).unwrap().database, "other");
        rig.undo_last();
        let rows = rig.rows_of();
        assert_eq!((rows.len(), &*rows[2], &*rows[4]), (13, "a0002", "a0004"));
        assert!(matches!(known(&rig), Some(Found::Document(_))));
        assert_eq!(rig.result().marks(), Marks::default());
        // The next page goes on where the first one ended, as if nothing had been deleted.
        rig.read(Reading::MoreOf(result, 0));
        assert_eq!(rig.result().lines()[0].loaded(), 12);
        assert_eq!(rig.rows_of().len(), 15);
    }

    #[test]
    fn takes_no_older_version_from_a_read_that_was_under_way() {
        covers!("FS-012", "ARC-047");
        let (mut rig, result) = both(3, 3);
        let path = |id: &str| {
            let text = format!("orders/{id}");
            firecraft_model::firestore::DocumentPath::from_text(&text).unwrap()
        };
        let first = rig.root().at("orders/a0000");
        let there = rig.open("orders");
        rig.write(WriteDeed::Delete(
            there,
            vec![first],
            Among::Picked,
            0,
            None,
        ));
        rig.answer_sheet(Answer::Yes);
        rig.act(Action::ShowTab(result));
        assert_eq!(rig.result().marks().deleted, 1);
        // The answer to a refresh holds `a0001`, which was deleted before the answer arrived.
        rig.ask(Reading::Refresh(result));
        rig.spawner.run_until_stalled();
        let spot = rig.root().at("orders/a0001");
        let several = rig.front.firestore.results.get_mut(&result).unwrap();
        let missed = firecraft_model::firestore::Timestamp::parse_rfc3339("2026-12-22T00:00:00Z");
        several.landed(&spot, &path("a0001"), None, missed.ok());
        several.settle_landed();
        assert_eq!((rig.rows_of().len(), rig.result().marks().deleted), (6, 2));
        rig.settle();
        // It is marked, as a collection has it: the refresh began before it was deleted.
        assert_eq!(rig.rows_of(), ["a0001", "a0002", "b0000", "b0001", "b0002"]);
        assert_eq!(rig.result().marks().deleted, 1);
        assert!(rig.result().rows().get(0).unwrap().is_deleted());
        assert_eq!(rig.result().lines()[0].unread(), 0);
        // The next refresh asks the server, which has it.
        rig.read(Reading::Refresh(result));
        assert_eq!(rig.rows_of().len(), 5);
    }

    /// Two targets that show ten documents each, and the open question before their refresh.
    fn asks_to_refresh() -> (Rig, TabId, Asker) {
        let (mut rig, result) = both(25, 25);
        rig.set("safety.large_read_items", 15);
        rig.settle();
        rig.read(Reading::Refresh(result));
        assert_eq!(asked(&rig, result), (2, 20));
        let asker = rig.front.firestore.question(Some(result)).unwrap().asker;
        (rig, result, asker)
    }

    fn asked(rig: &Rig, result: TabId) -> (usize, u64) {
        let question = rig.front.firestore.question(Some(result)).unwrap();
        (question.targets, question.read.items)
    }

    #[test]
    fn asks_anew_before_a_large_read_when_a_page_has_another_size() {
        covers!("PRD-015", "FS-012");
        let (mut rig, result, asker) = asks_to_refresh();
        rig.forget();
        rig.set("behavior.firestore_page_size", 20);
        rig.settle();
        assert_eq!((asked(&rig, result), rig.sent()), ((2, 40), 0));
        rig.read(Reading::Answer(asker, true));
        assert_eq!((rig.sent(), rig.rows_of().len()), (2, 40));
        let lines = rig.result().lines();
        assert!(lines.iter().all(|line| !line.not_read && !line.is_before()));
    }

    /// The page size can change at the moment that the user agrees.
    #[test]
    fn keeps_the_rows_of_a_target_that_what_was_agreed_to_does_not_reach() {
        covers!("PRD-015", "FS-012");
        let (mut rig, result, asker) = asks_to_refresh();
        rig.set("behavior.firestore_page_size", 20);
        rig.read(Reading::Answer(asker, true));
        let lines = rig.result().lines();
        let there: Vec<_> = lines
            .iter()
            .map(|line| (line.loaded(), line.is_before()))
            .collect();
        assert_eq!(there, [(20, false), (10, true)]);
        assert_eq!(rig.rows_of().len(), 30);
        assert!(rig.front.firestore.question(Some(result)).is_none());
    }

    #[test]
    fn is_in_the_history_once_whichever_way_it_began() {
        covers!("FS-055");
        // Declined, and then begun with a refresh.
        let (mut rig, tab) = two(12, 12);
        let before = runs(&rig);
        rig.set("safety.large_read_items", 15);
        rig.settle();
        let result = rig.run_on(tab, &[DEFAULT, "other"]);
        let asker = |rig: &Rig| {
            let question = rig.front.firestore.question(Some(result)).unwrap();
            question.asker
        };
        rig.read(Reading::Answer(asker(&rig), false));
        assert_eq!(runs(&rig), before, "nothing ran");
        rig.read(Reading::Refresh(result));
        rig.read(Reading::Answer(asker(&rig), true));
        assert_eq!(rig.rows_of().len(), 20);
        assert_eq!(runs(&rig), before + 2, "each target ran");
        // What only reads again or on is no run.
        rig.read(Reading::Refresh(result));
        rig.read(Reading::Answer(asker(&rig), true));
        rig.read(Reading::MoreOf(result, 0));
        rig.read(Reading::Answer(asker(&rig), true));
        assert_eq!((rig.rows_of().len(), runs(&rig)), (22, before + 2));
        // So the query is there after a restart.
        let mut rig = rig.started_again();
        rig.set("safety.large_read_items", 100);
        rig.settle();
        rig.read(Reading::Load(rig.front()));
        assert!(!rig.result().is_lost());
        assert_eq!(rig.rows_of().len(), 20);
    }

    #[test]
    fn that_was_stopped_is_a_run_of_the_targets_that_are_tried_again() {
        covers!("FS-055");
        let (mut rig, tab) = two(3, 3);
        let before = runs(&rig);
        rig.act(Action::ShowTab(tab));
        rig.read(Reading::ChooseTargets(tab));
        rig.choose_databases(&[DEFAULT, "other"]);
        rig.ask(Reading::RunOnTargets(true));
        let result = rig.front();
        rig.ask(Reading::Stop(result));
        rig.settle();
        assert_eq!(rig.rows_of().len(), 0);
        let stopped = runs(&rig);
        rig.read(Reading::MoreOf(result, 1));
        assert_eq!(rig.rows_of().len(), 3);
        assert!(runs(&rig) > before, "the one that was tried again ran");
        rig.read(Reading::MoreOf(result, 0));
        let all = runs(&rig);
        assert_eq!(all, before + 2, "{before} {stopped}");
        rig.read(Reading::Refresh(result));
        assert_eq!((rig.rows_of().len(), runs(&rig)), (6, all));
        let mut rig = rig.started_again();
        rig.read(Reading::Load(rig.front()));
        assert_eq!(rig.rows_of().len(), 6);
    }

    #[test]
    fn keeps_nothing_of_a_connection_that_was_removed() {
        covers!("CON-136", "UX-024");
        for foreign_first in [false, true] {
            let (mut rig, tab) = two(3, 3);
            let second = rig.add_emulator("second-project", "Second");
            rig.settle();
            let (tab, stays) = if foreign_first {
                let there = Spot::database(&second, DEFAULT).at("orders");
                rig.read(Reading::Open(there));
                (rig.front(), 1)
            } else {
                (tab, 0)
            };
            let result = rig.run_on(tab, &[DEFAULT]);
            assert_eq!(rig.result().lines().len(), 2);
            assert_eq!(rig.result().lines()[stays].goal.connection, rig.connection);
            removed(&mut rig, &second, "Second");
            let kept = rig.call::<Get>(GetParams {});
            let kept = serde_json::to_string(&kept).unwrap();
            assert!(kept.contains(&rig.connection), "{kept}");
            assert!(!kept.contains(&second), "{foreign_first}: {kept}");
            if !foreign_first {
                assert_eq!(rig.front(), result);
                assert!(rig.result().lines()[1].gone, "it says so while it is open");
                let mut rig = rig.started_again();
                assert_eq!(rig.result().lines().len(), 1);
                rig.read(Reading::Load(rig.front()));
                assert_eq!(rig.rows_of().len(), 3);
            }
            // Nor does a later save bring it back.
            let here = Spot::database(&rig.connection, DEFAULT).at("later");
            rig.read(Reading::Open(here));
            rig.settle();
            let kept = serde_json::to_string(&rig.call::<Get>(GetParams {})).unwrap();
            assert!(kept.contains("later"), "{kept}");
            assert!(!kept.contains(&second), "{foreign_first}: {kept}");
        }
    }

    #[test]
    fn counts_nothing_of_a_connection_that_went_while_it_was_read() {
        covers!("CON-136", "SEC-061");
        let (mut rig, tab) = two(300, 3);
        rig.set("behavior.firestore_page_size", 300);
        let second = rig.add_emulator("second-project", "Second");
        rig.settle();
        let result = rig.run_on(tab, &[DEFAULT]);
        assert_eq!(rig.rows_of().len(), 600);
        // Its documents have come, more than are taken in at once, when the connection goes.
        rig.ask(Reading::Refresh(result));
        let params = RemoveParams { connection: second };
        let _removing = rig.sends_itself::<Remove>(Caller::Interface, params, "Second");
        rig.settle();
        let line = &rig.result().lines()[1];
        assert!(line.gone && line.unread() == 0 && line.loaded() == 0);
        assert!(line.halted.is_none());
        assert_eq!((rig.rows_of().len(), rig.result().unread()), (300, 0));
        assert!(rig.result().why_not_all().is_none());
    }

    #[test]
    fn is_read_again_as_far_as_it_was_and_asks_about_all_of_it() {
        covers!("FS-012", "PRD-015");
        let (mut rig, result) = both(35, 3);
        rig.read(Reading::MoreOf(result, 0));
        rig.read(Reading::MoreOf(result, 0));
        assert_eq!(rig.rows_of().len(), 33);
        rig.put("orders/a0000", json!({"n": {"stringValue": "new"}}));
        rig.forget();
        rig.read(Reading::Refresh(result));
        assert_eq!((rig.sent(), rig.rows_of().len()), (4, 33));
        assert_eq!(rig.field(result, 0, "n"), string("new"));
        assert!(rig.result().lines()[0].has_next());
        // A page more is a page more after that too.
        rig.read(Reading::MoreOf(result, 0));
        assert_eq!(rig.rows_of().len(), 38);
        rig.set("safety.large_read_items", 45);
        rig.settle();
        rig.forget();
        rig.read(Reading::Refresh(result));
        let question = rig.front.firestore.question(Some(result)).unwrap();
        assert_eq!((question.targets, question.read.items), (2, 50));
        assert_eq!((rig.sent(), rig.rows_of().len()), (0, 38));
        rig.read(Reading::Answer(question.asker, true));
        assert_eq!(rig.rows_of().len(), 38);
        // A run begins with the first pages again.
        rig.set("safety.large_read_items", 1000);
        rig.settle();
        rig.act(Action::DuplicateTab(result));
        rig.read(Reading::Load(rig.front()));
        assert_eq!(rig.rows_of().len(), 13);
    }

    #[test]
    fn has_a_later_page_refused_and_keeps_what_was_there() {
        covers!("FS-012");
        let (mut rig, tab) = two(25, 0);
        let result = rig.run_on(tab, &[DEFAULT, "other"]);
        rig.read(Reading::MoreOf(result, 0));
        assert_eq!(rig.rows_of().len(), 20);
        // The first page is answered, and nothing after it.
        rig.refuse_after(1);
        rig.read(Reading::Refresh(result));
        let line = &rig.result().lines()[0];
        assert_eq!((line.loaded(), line.is_before()), (20, true));
        assert_eq!(line.halted.as_ref().unwrap().why, Why::Refused);
        rig.answer_all();
        rig.read(Reading::ReadTarget(result, 0));
        let line = &rig.result().lines()[0];
        assert!(line.halted.is_none() && !line.is_before());
        let rows = rig.rows_of();
        assert_eq!((rows.len(), &*rows[10], &*rows[19]), (20, "a0010", "a0019"));
        // One of which nothing was read before keeps what came of it.
        rig.act(Action::DuplicateTab(result));
        let again = rig.front();
        rig.mood(Mood::Breaks(5));
        rig.read(Reading::Load(again));
        rig.mood(Mood::Answers);
        assert_eq!(rig.result().lines()[0].loaded(), 5);
        rig.refuse_after(0);
        rig.read(Reading::Refresh(again));
        let line = &rig.result().lines()[0];
        assert_eq!((line.loaded(), line.halted.is_some()), (5, true));
    }

    #[test]
    fn has_a_peek_show_the_document_as_the_row_has_it() {
        covers!("UX-312");
        let (mut rig, tab) = two(3, 0);
        let connection = rig.connection.clone();
        rig.read(Reading::ChooseTargets(tab));
        rig.choose_databases(&[DEFAULT]);
        let choosing = rig.front.firestore.choosing.as_mut().unwrap();
        assert!(choosing.add_path("orders", true));
        rig.read(Reading::RunOnTargets(true));
        let result = rig.front();
        assert_eq!(rig.rows_of().len(), 6, "each document in both targets");
        // Another program changes one, and only the second target is read again.
        rig.other_writes("orders/a0001", json!({"n": {"stringValue": "new"}}));
        let several = rig.front.firestore.results.get_mut(&result).unwrap();
        let whole_group = several.lines()[1].goal.way.is_group();
        assert!(whole_group);
        rig.act(Action::Firestore(Reading::MoreOf(result, 1)));
        let spot = Spot::database(&connection, DEFAULT).at("orders/a0001");
        let shown = |rig: &Rig, line| match rig.front.firestore.known_in(result, line, &spot) {
            Some(Found::Document(row)) => row.fields.get("n").cloned(),
            _ => None,
        };
        let old = Some(Value::Integer(1));
        assert_eq!(rig.field(result, 1, "n"), old);
        assert_eq!(rig.field(result, 4, "n"), string("new"));
        assert_eq!(shown(&rig, Some(0)), old);
        assert_eq!(shown(&rig, Some(1)), string("new"));
        assert_eq!(shown(&rig, None), string("new"), "the last version of it");
    }

    #[test]
    fn counts_a_peek_at_another_of_its_connections() {
        covers!("FS-140");
        let (mut rig, tab) = two(3, 3);
        let second = rig.add_emulator("second-project", "Second");
        rig.settle();
        let result = rig.run_on(tab, &[DEFAULT]);
        let there = Spot::database(&second, DEFAULT);
        let reads = |rig: &Rig, spot: &Spot| {
            let meter = &rig.front.firestore.meter;
            let of = meter.of_tab(&tab_name(result), spot, true);
            of.exact.reads + of.estimated.reads
        };
        let before = reads(&rig, &there);
        rig.read(Reading::Peek {
            spot: there.at("orders/nobody"),
            line: None,
            told: true,
        });
        assert_eq!(reads(&rig, &there), before + 1);
        // One in a database that the tab does not read is no read of the tab.
        let other = Spot::database(&second, "elsewhere");
        rig.read(Reading::Peek {
            spot: other.at("orders/nobody"),
            line: None,
            told: true,
        });
        assert_eq!(reads(&rig, &other), 0);
    }

    #[test]
    fn of_a_group_below_a_document_that_is_asked_for_can_be_chosen() {
        covers!("FS-057");
        let mut rig = Rig::new();
        for user in ["ada", "bob"] {
            rig.put(&format!("users/{user}/orders/{user}-one"), json!({}));
            rig.put(&format!("users/{user}/old/x/orders/{user}-two"), json!({}));
        }
        let _ = rig.open("users/ada/orders");
        let query = |parent: &str| {
            let query = json!({"firecraft": "query", "formatVersion": 1, "parent": parent,
                "structuredQuery": {"from": [
                    {"collectionId": "orders", "allDescendants": true}]}});
            let text = query.to_string();
            firecraft_model::firestore::query::read_query(text.as_bytes()).unwrap()
        };
        let spot = rig.root().at("users/ada/orders");
        let connections = &rig.front.connections;
        rig.front.firestore.choose_answered(
            query("users/{user_id}"),
            spot,
            crate::app::front::firestore::collection::Answered::default(),
            connections,
        );
        let asking = rig.front.firestore.asking.as_mut().unwrap();
        asking.set(0, Draft::String(String::from("bob")));
        rig.read(Reading::Settle(true));
        assert!(rig.front.firestore.choosing.is_some());
        rig.forget();
        rig.read(Reading::RunOnTargets(true));
        assert_eq!(
            rig.rows_of(),
            ["users/bob/old/x/orders/bob-two", "users/bob/orders/bob-one"]
        );
        assert!(matches!(
            &rig.result().lines()[0].goal.way,
            Way::Group { below: Some(below), .. } if below == "users/bob"
        ));
    }

    #[test]
    fn lets_go_of_the_documents_of_a_connection_that_is_another_projects_now() {
        covers!("CON-136", "SEC-061");
        let (mut rig, tab) = two(12, 3);
        let second = rig.add_emulator("second-project", "Second");
        rig.settle();
        let result = rig.run_on(tab, &[DEFAULT]);
        assert_eq!(rig.rows_of().len(), 20);
        let file = rig.call::<Export>(ExportParams {
            sections: Some(vec![FileSection::Connections]),
        });
        let contents = file.contents.replace("second-project", "third-project");
        assert_ne!(contents, file.contents);
        let params = |confirmed: Vec<String>| ImportParams {
            contents: contents.clone(),
            sections: vec![FileSection::Connections],
            apply: !confirmed.is_empty(),
            confirmed,
            connections: vec![ConnectionChoice {
                id: second.clone(),
                choice: Choice::Replace,
                name: None,
            }],
            queries: Default::default(),
        };
        let _ = rig.call::<Import>(params(Vec::new()));
        let _ = rig.call::<Import>(params(vec![format!("connection:{second}:hosts")]));
        rig.settle();
        let line = &rig.result().lines()[1];
        assert_eq!(
            (line.loaded(), line.gone, line.has_next()),
            (0, false, false)
        );
        assert_eq!(line.halted.as_ref().unwrap().why, Why::Refused);
        assert_eq!(rig.rows_of().len(), 10, "the others stay");
        // Read again, it is the other project that is asked.
        rig.forget();
        rig.read(Reading::MoreOf(result, 1));
        let sent = rig.network.sent.lock().unwrap().clone();
        assert!(
            sent.len() == 1 && sent[0].contains("third-project"),
            "{sent:?}"
        );
        assert_eq!(rig.rows_of().len(), 20);
    }

    #[test]
    fn lets_go_of_the_documents_of_an_emulator_in_place_of_which_another_is_read() {
        covers!("LOC-041");
        let (mut rig, result) = both(12, 3);
        assert_eq!(rig.rows_of().len(), 13);
        rig.replaces(|it| it["emulators"][0]["address"] = json!("http://127.0.0.1:8081"));
        rig.settle();
        assert!(rig.rows_of().is_empty());
        for line in rig.result().lines() {
            let why = &line.halted.as_ref().unwrap().report.message;
            assert!(why.contains("another address"), "{why}");
            assert!(!line.has_next());
        }
        rig.read(Reading::Refresh(result));
        assert_eq!(rig.rows_of().len(), 13);
    }

    #[test]
    fn is_not_run_while_a_collection_is_typed_and_not_added() {
        covers!("PRD-015");
        let (mut rig, tab) = two(3, 3);
        rig.read(Reading::ChooseTargets(tab));
        let choosing = rig.front.firestore.choosing.as_mut().unwrap();
        choosing.type_path("  ");
        assert!(choosing.refusal().is_none());
        choosing.type_path("users");
        assert!(choosing.refusal().unwrap().contains("Add the collection"));
        let before = rig.front();
        rig.forget();
        rig.read(Reading::RunOnTargets(true));
        assert_eq!((rig.front(), rig.sent()), (before, 0));
        let choosing = rig.front.firestore.choosing.as_mut().unwrap();
        // What cannot be added is still there to be seen to.
        assert!(!choosing.add_path("users/ada", false));
        assert!(choosing.refusal().is_some());
        assert!(choosing.add_path("users", false));
        assert!(choosing.refusal().is_none());
        choosing.type_path("other");
        choosing.type_path("");
        assert!(choosing.refusal().is_none());
    }

    #[test]
    fn is_read_no_further_after_a_refresh_that_broke_off() {
        covers!("FS-012");
        let (mut rig, tab) = two(65, 0);
        let result = rig.run_on(tab, &[DEFAULT, "other"]);
        rig.read(Reading::MoreOf(result, 0));
        assert_eq!(rig.rows_of().len(), 20);
        for round in 0..3 {
            rig.refuse_after(1);
            rig.read(Reading::Refresh(result));
            assert_eq!(rig.result().lines()[0].loaded(), 20, "{round}");
            rig.answer_all();
            rig.read(Reading::ReadTarget(result, 0));
            assert_eq!(rig.rows_of().len(), 20, "{round}");
            rig.read(Reading::Refresh(result));
            assert_eq!(rig.rows_of().len(), 20, "{round}");
        }
    }

    #[test]
    fn is_read_again_as_far_as_it_is_loaded_after_a_page_that_broke_off() {
        covers!("FS-012");
        let (mut rig, tab) = two(65, 0);
        let result = rig.run_on(tab, &[DEFAULT, "other"]);
        // The next page breaks off after three documents, and the one after it goes on from there.
        rig.mood(Mood::Breaks(3));
        rig.read(Reading::MoreOf(result, 0));
        assert_eq!(rig.rows_of().len(), 13);
        assert!(rig.result().lines()[0].halted.is_some());
        rig.answer_all();
        rig.read(Reading::MoreOf(result, 0));
        assert_eq!(rig.rows_of().len(), 23);
        rig.forget();
        rig.read(Reading::Refresh(result));
        assert_eq!(rig.rows_of().len(), 30, "less is read than was loaded");
        // Whole pages are read as often as there are.
        rig.read(Reading::Refresh(result));
        assert_eq!(rig.rows_of().len(), 30);
    }

    /// The last document of many changes elsewhere, which only another tab has read, and is
    /// deleted there while `tab` is read again: its answer holds the newer version, and is so long
    /// that the deletion comes in between. Gives the path.
    fn deleted_meanwhile(rig: &mut Rig, tab: TabId) -> &'static str {
        let path = "orders/a0249";
        rig.other_writes(path, json!({"n": {"stringValue": "newer"}}));
        let orders = rig.root().at("orders");
        rig.read(Reading::OpenInNewTab(orders));
        let there = rig.front();
        assert_ne!(there, tab);
        let gone = vec![rig.root().at(path)];
        rig.write(WriteDeed::Delete(there, gone, Among::Picked, 0, None));
        let asked = rig.question().number;
        rig.ask(Reading::Refresh(tab));
        rig.spawner.run_until_stalled();
        rig.ask(Reading::Write(WriteDeed::Answer(asked, Answer::Yes)));
        rig.settle();
        rig.agree();
        assert!(rig.held(path).is_none());
        path
    }

    #[test]
    fn has_no_document_come_back_that_was_deleted_in_a_newer_version() {
        covers!("FS-012", "ARC-047");
        let (mut rig, tab) = two(250, 1);
        rig.set("behavior.firestore_page_size", 250);
        rig.settle();
        let result = rig.run_on(tab, &[DEFAULT, "other"]);
        let path = deleted_meanwhile(&mut rig, result);
        rig.act(Action::ShowTab(result));
        // The answer holds it, so it is there marked, and as no document.
        assert_eq!(rig.result().marks().deleted, 1);
        assert!(rig.result().count().starts_with("250 "));
        let spot = rig.root().at(path);
        assert!(rig.front.firestore.known_in(result, None, &spot).is_none());
        // One that is created there afterwards is another document, and stays.
        rig.put(path, json!({}));
        rig.read(Reading::Refresh(result));
        assert_eq!(rig.rows_of().len(), 251);
        assert_eq!(rig.result().marks().deleted, 0);

        // A collection takes it no other way.
        let (mut rig, tab) = two(250, 1);
        rig.set("behavior.firestore_page_size", 250);
        rig.settle();
        rig.read(Reading::Refresh(tab));
        assert_eq!(rig.ids(tab).len(), 250);
        let _ = deleted_meanwhile(&mut rig, tab);
        assert_eq!(rig.there(tab).len(), 249);
    }
}
