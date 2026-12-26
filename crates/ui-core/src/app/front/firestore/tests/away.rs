//! What a connection that cannot be read now leaves in view, and what is said in the place of
//! asking something through it (LOC-015).

#[cfg(test)]
mod a_connection_that_cannot_be_read {
    use firecraft_engine::Caller;
    use firecraft_engine::commands::connections::{Remove, RemoveParams};
    use firecraft_engine::commands::saved_queries::{
        DatabaseParams, Save, SaveParams, ScopeParams,
    };
    use firecraft_engine::commands::settings::{
        Choice, ConnectionChoice, Export, ExportParams, FileSection, Import, ImportParams,
    };
    use firecraft_model::{Category, Error, error_code};
    use firecraft_testkit::covers;
    use serde_json::json;

    use super::super::{Action, Reading, Rig, TabId, Why};
    use crate::app::front::editing::Move;
    use crate::app::front::firestore::library::{LibraryDeed, no_place};
    use crate::app::front::firestore::spot::Spot;
    use crate::app::front::firestore::words::{Sought, refusal};
    use crate::app::view::Load;
    use crate::data_views::rows::More;

    const DEFAULT: &str = "(default)";
    const PART: &str = "The connection cannot be read, or it is not saved any more";
    const WHOLE: &str = "Your saved connections could not be read.";

    /// The result of `orders`, `count` each, on two connections, of which the second's ID is given.
    fn on_two(count: usize) -> (Rig, TabId, String) {
        let (mut rig, tab) = Rig::with_two_databases(count, 0);
        let second = rig.add_emulator("second-project", "Second");
        rig.settle();
        let result = rig.run_on(tab, &[DEFAULT]);
        assert_eq!(rig.result().lines().len(), 2);
        rig.forget();
        (rig, result, second)
    }

    /// Has the list read once more, in which every connection can be read.
    fn found_again(rig: &mut Rig) {
        rig.add_emulator("another-project", "Another");
        rig.settle();
    }

    /// `reading` sends nothing, and says `why`.
    fn refuses(rig: &mut Rig, reading: Reading, why: &str) {
        let what = format!("{reading:?}");
        rig.forget();
        rig.news();
        rig.read(reading);
        assert_eq!(rig.sent(), 0, "{what}");
        let news = rig.news();
        let [said] = news.as_slice() else {
            panic!("{} notices for {what}", news.len());
        };
        let said = &said.text;
        assert!(said.starts_with("Nothing was done. "), "{what}: {said}");
        assert!(said.contains(why), "{what}: {said}");
    }

    #[test]
    fn keeps_its_rows_in_a_result_whichever_target_it_is() {
        covers!("LOC-015", "FS-012");
        for lost in [0, 1] {
            let (mut rig, result, second) = on_two(12);
            let ids = [rig.connection.clone(), second];
            let rows = rig.rows_of();
            assert_eq!(rows.len(), 20);
            rig.front.connections.lose_one(&ids[lost]);
            rig.settle();
            let line = &rig.result().lines()[lost];
            assert!(line.away().unwrap().starts_with(PART), "{lost}");
            assert_eq!((line.loaded(), line.more()), (10, More::MayExist));
            assert!(!line.gone && !line.has_next() && line.this().is_some());
            let other = &rig.result().lines()[1 - lost];
            assert!(other.away().is_none() && other.has_next());
            assert_eq!(rig.rows_of(), rows, "{lost}");
            refuses(&mut rig, Reading::MoreOf(result, lost), PART);
            assert_eq!(rig.rows_of(), rows);

            // The other one is read again, counted and read on, and these stay as they were.
            rig.forget();
            rig.read(Reading::Refresh(result));
            assert_eq!((rig.sent(), rig.rows_of()), (1, rows.clone()), "{lost}");
            let lines = rig.result().lines();
            assert!(lines.iter().all(|line| line.is_read()));
            assert!(lines[lost].is_before() && !lines[1 - lost].is_before());
            assert_eq!(rig.result().counted(), (1, 1), "{lost}");
            assert!(lines.iter().all(|line| line.halted.is_none()));
            // A new run asks no more of it than a refresh.
            rig.front.connections.lose_one(&ids[lost]);
            rig.read(Reading::Load(result));
            assert_eq!(rig.rows_of(), rows, "{lost}");
            rig.front.connections.lose_one(&ids[lost]);
            rig.settle();
            rig.forget();
            rig.read(Reading::CountShown(result));
            assert_eq!(rig.sent(), 1, "{lost}");

            // Once it can be read again unchanged, all of it works again.
            found_again(&mut rig);
            let line = &rig.result().lines()[lost];
            assert!(line.away().is_none() && line.has_next());
            rig.forget();
            rig.read(Reading::MoreOf(result, lost));
            assert_eq!((rig.sent(), rig.rows_of().len()), (1, 22));
            rig.read(Reading::Refresh(result));
            assert_eq!(rig.rows_of().len(), 22);
        }
    }

    #[test]
    fn keeps_its_rows_when_none_of_the_list_can_be_read() {
        covers!("LOC-015", "FS-012");
        let (mut rig, result, _) = on_two(3);
        rig.front.connections.lose(true);
        rig.settle();
        let lines = rig.result().lines();
        assert!(lines.iter().all(|line| line.away() == Some(WHOLE)));
        assert!(lines.iter().all(|line| !line.gone));
        for reading in [
            Reading::Refresh(result),
            Reading::Load(result),
            Reading::Again(result),
            Reading::MoreOf(result, 1),
            Reading::CountShown(result),
            Reading::StartAfter(result, 0, rig.root().at("orders/a0001")),
        ] {
            refuses(&mut rig, reading, WHOLE);
            assert_eq!(rig.rows_of().len(), 6);
            assert!(rig.result().halted.is_none());
        }
        found_again(&mut rig);
        rig.forget();
        rig.read(Reading::Refresh(result));
        assert_eq!((rig.sent(), rig.rows_of().len()), (2, 6));
    }

    #[test]
    fn lets_its_rows_go_when_it_was_removed_or_leads_elsewhere_after_all() {
        covers!("LOC-015", "CON-136");
        // Removed, which the engine tells while the rest cannot be read either.
        let (mut rig, _, second) = on_two(3);
        let engine = rig.engine.by(Caller::Interface);
        let params = RemoveParams {
            connection: second.clone(),
        };
        rig.front.connections.lose_one(&second);
        rig.settle();
        assert_eq!(rig.rows_of().len(), 6);
        let _removing = engine.call_confirming::<Remove>(params, vec!["Second".to_owned()]);
        rig.settle();
        let line = &rig.result().lines()[1];
        assert!(line.gone && line.away().is_none());
        assert_eq!(rig.rows_of().len(), 3);
        // It stays so, though the list cannot be read after that.
        rig.front.connections.lose(true);
        rig.settle();
        assert!(rig.result().lines()[1].gone);
        assert_eq!(rig.rows_of().len(), 3);

        // Another project's by the time that it can be read again.
        let (mut rig, _, second) = on_two(3);
        let file = rig.call::<Export>(ExportParams {
            sections: Some(vec![FileSection::Connections]),
        });
        rig.front.connections.lose_one(&second);
        rig.settle();
        assert_eq!(rig.rows_of().len(), 6);
        let params = |confirmed: Vec<String>| ImportParams {
            contents: file.contents.replace("second-project", "third-project"),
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
        assert_eq!((line.loaded(), line.gone), (0, false));
        assert_eq!(line.halted.as_ref().unwrap().why, Why::Refused);
        assert_eq!(rig.rows_of().len(), 3);
    }

    #[test]
    fn keeps_its_rows_through_a_refresh_during_which_it_comes_back() {
        covers!("LOC-015", "FS-012");
        // It is not asked, and is there again before the others have answered.
        let (mut rig, result, second) = on_two(3);
        let Some(Load::Ready(all)) = rig.front.connections.load().cloned() else {
            panic!("the list is not read");
        };
        rig.front.connections.lose_one(&second);
        rig.ask(Reading::Refresh(result));
        rig.front.connections.give(all);
        rig.settle();
        assert_eq!(rig.rows_of().len(), 6);
        assert_eq!(rig.sent(), 1);
        let line = &rig.result().lines()[1];
        assert!(line.away().is_none() && line.is_read() && line.halted.is_none());
        rig.forget();
        rig.read(Reading::Refresh(result));
        assert_eq!((rig.sent(), rig.rows_of().len()), (2, 6));
    }

    #[test]
    fn keeps_its_rows_when_the_engine_alone_cannot_find_it() {
        covers!("LOC-015", "FS-012");
        let (mut rig, result, second) = on_two(3);
        let engine = rig.engine.by(Caller::Interface);
        let params = RemoveParams { connection: second };
        let _removing = engine.call_confirming::<Remove>(params, vec!["Second".to_owned()]);
        rig.spawner.run_until_stalled();
        // The list that is shown still has it.
        let _ = rig.engine.take_changes();
        rig.read(Reading::Refresh(result));
        assert_eq!(rig.sent(), 1);
        let line = &rig.result().lines()[1];
        assert!(line.away().is_none() && !line.gone);
        assert_eq!((line.loaded(), rig.rows_of().len()), (3, 6));
        // It is not said to be read, and why it was not is said beside its documents.
        assert!(line.is_before() && !line.has_next());
        assert_eq!(rig.result().counted(), (1, 1));
        let refused = &line.halted.as_ref().unwrap().report;
        assert!(refused.message.contains("not read again"));
        assert!(
            refused
                .next_step
                .contains("cannot be read, or it is not saved")
        );
        // Trying again asks for it alone, and what is shown stays.
        rig.forget();
        rig.read(Reading::ReadTarget(result, 1));
        assert_eq!((rig.sent(), rig.rows_of().len()), (0, 6));
        let lines = rig.result().lines();
        assert!(lines[0].halted.is_none() && !lines[0].is_before());
        assert!(lines[1].halted.is_some() && lines[1].is_before());
    }

    #[test]
    fn has_its_target_read_alone_once_it_is_back() {
        covers!("LOC-015", "FS-012", "PRD-015");
        let (mut rig, result, second) = on_two(3);
        rig.read(Reading::Clear(result));
        rig.front.connections.lose_one(&second);
        rig.settle();
        rig.forget();
        rig.read(Reading::Load(result));
        assert_eq!((rig.sent(), rig.rows_of().len()), (1, 3));
        assert_eq!(rig.result().counted(), (1, 1));
        assert!(!rig.result().can_read_alone(1));
        refuses(&mut rig, Reading::ReadTarget(result, 1), PART);

        found_again(&mut rig);
        let can = |rig: &Rig| [0, 1].map(|at| rig.result().can_read_alone(at));
        assert_eq!(can(&rig), [false, true]);
        // The limit is that of a read of it alone, and what is answered is about it alone.
        rig.set("safety.large_read_items", 5);
        rig.settle();
        rig.forget();
        rig.read(Reading::ReadTarget(result, 1));
        let question = rig.front.firestore.question(Some(result)).unwrap();
        assert_eq!((question.targets, &question.spot.connection), (1, &second));
        assert_eq!((rig.sent(), rig.rows_of().len()), (0, 3));
        rig.read(Reading::Answer(question.asker, true));
        assert_eq!((rig.sent(), rig.rows_of().len()), (1, 6));
        assert_eq!(rig.result().counted(), (2, 0));
        assert_eq!(can(&rig), [false, false]);
        // One that was read before the others is read again alone, too.
        rig.set("safety.large_read_items", 1000);
        rig.settle();
        rig.front.connections.lose_one(&second);
        rig.read(Reading::Refresh(result));
        found_again(&mut rig);
        assert_eq!(can(&rig), [false, true]);
        rig.forget();
        rig.read(Reading::ReadTarget(result, 1));
        assert_eq!((rig.sent(), rig.rows_of().len()), (1, 6));
        assert_eq!(rig.result().counted(), (2, 0));
    }

    /// The result of [`on_two`], with a limit of 5 for large reads and the second target, which was
    /// not read with the first, back again.
    fn left_out(count: usize) -> (Rig, TabId, String) {
        let (mut rig, result, second) = on_two(count);
        rig.front.connections.lose_one(&second);
        rig.read(Reading::Refresh(result));
        found_again(&mut rig);
        assert!(rig.result().can_read_alone(1));
        rig.set("safety.large_read_items", 5);
        rig.settle();
        rig.forget();
        (rig, result, second)
    }

    /// How many queries were sent: the databases of a connection that comes or goes are listed too.
    fn queries(rig: &Rig) -> usize {
        let sent = rig.network.sent.lock().unwrap();
        sent.iter().filter(|url| url.contains(":runQuery")).count()
    }

    fn removes(rig: &mut Rig, connection: String, name: &str) {
        let engine = rig.engine.by(Caller::Interface);
        let params = RemoveParams { connection };
        let _removing = engine.call_confirming::<Remove>(params, vec![name.to_owned()]);
        rig.settle();
    }

    #[test]
    fn has_a_declined_or_stopped_read_of_its_target_tried_again_alone() {
        covers!("LOC-015", "PRD-015", "FS-012");
        for stops in [false, true] {
            let (mut rig, result, _) = left_out(8);
            if stops {
                rig.set("safety.large_read_items", 1000);
                rig.settle();
                rig.forget();
                rig.ask(Reading::ReadTarget(result, 1));
                rig.ask(Reading::Stop(result));
                rig.settle();
            } else {
                rig.read(Reading::ReadTarget(result, 1));
                rig.no(result);
            }
            let halted = &rig.result().halted.as_ref().unwrap().report;
            let said = "One target was not read again: what is shown of it is from before.";
            assert_eq!(halted.message, said, "{stops}");
            rig.set("safety.large_read_items", 1000);
            rig.settle();
            rig.forget();
            rig.read(Reading::Again(result));
            assert_eq!((rig.sent(), rig.rows_of().len()), (1, 16), "{stops}");
            assert_eq!(rig.result().counted(), (2, 0));
            assert!(rig.result().halted.is_none());
        }
    }

    #[test]
    fn has_its_target_read_only_after_the_page_of_another_one() {
        covers!("LOC-015", "PRD-015");
        let (mut rig, result, _) = left_out(35);
        rig.set("safety.large_read_items", 1000);
        rig.settle();
        rig.forget();
        rig.ask(Reading::MoreOf(result, 0));
        let why = rig.result().why_not_alone().unwrap();
        rig.news();
        rig.ask(Reading::ReadTarget(result, 1));
        let news = rig.news();
        assert!(news[0].text.contains(&why), "{}", news[0].text);
        rig.settle();
        // The page came whole, and nothing else was read.
        assert_eq!((rig.sent(), rig.rows_of().len()), (1, 30));
        assert!(rig.result().lines()[0].halted.is_none());
        assert!(rig.result().why_not_alone().is_none());
        rig.read(Reading::ReadTarget(result, 1));
        assert_eq!((rig.sent(), rig.result().counted()), (2, (2, 0)));
    }

    #[test]
    fn closes_the_question_of_its_target_when_it_is_removed() {
        covers!("CON-136", "PRD-015");
        for alone in [false, true] {
            let (mut rig, result, second) = left_out(35);
            if !alone {
                rig.set("safety.large_read_items", 1000);
                rig.settle();
                rig.read(Reading::ReadTarget(result, 1));
                rig.set("safety.large_read_items", 5);
                rig.settle();
            }
            rig.forget();
            rig.read(if alone {
                Reading::ReadTarget(result, 1)
            } else {
                Reading::MoreOf(result, 1)
            });
            let question = rig.front.firestore.question(Some(result)).unwrap();
            assert_eq!(question.spot.connection, second, "{alone}");
            removes(&mut rig, second, "Second");
            assert!(rig.front.firestore.question(Some(result)).is_none());
            // A yes that was on its way does nothing, and nothing untrue is said.
            rig.read(Reading::Answer(question.asker, true));
            assert_eq!(rig.sent(), 0, "{alone}");
            assert!(rig.result().halted.is_none(), "{alone}");
            assert!(rig.result().lines()[1].gone);
            // What is asked for now is asked of the target that is left.
            rig.set("safety.large_read_items", 1000);
            rig.settle();
            rig.read(Reading::Refresh(result));
            assert_eq!((rig.sent(), rig.rows_of().len()), (1, 10), "{alone}");
        }
    }

    #[test]
    fn has_no_target_read_while_the_question_about_it_is_open() {
        covers!("LOC-015", "PRD-015");
        let (mut rig, result, second) = left_out(8);
        rig.read(Reading::ReadTarget(result, 1));
        let asker = rig.front.firestore.question(Some(result)).unwrap().asker;
        rig.front.connections.lose_one(&second);
        rig.settle();
        refuses(&mut rig, Reading::Answer(asker.clone(), true), PART);
        found_again(&mut rig);
        rig.forget();
        rig.read(Reading::Answer(asker, true));
        assert_eq!((rig.sent(), rig.result().counted()), (1, (2, 0)));
    }

    #[test]
    fn has_a_target_that_was_never_read_tried_again() {
        covers!("LOC-015", "FS-012");
        let (mut rig, result, second) = on_two(3);
        rig.read(Reading::Clear(result));
        rig.front.connections.lose_one(&second);
        rig.settle();
        rig.read(Reading::Load(result));
        found_again(&mut rig);
        let engine = rig.engine.by(Caller::Interface);
        let params = RemoveParams { connection: second };
        let _removing = engine.call_confirming::<Remove>(params, vec!["Second".to_owned()]);
        rig.spawner.run_until_stalled();
        // The list that is shown still has it.
        let _ = rig.engine.take_changes();
        rig.read(Reading::ReadTarget(result, 1));
        let line = &rig.result().lines()[1];
        assert!(line.this().is_none(), "nothing was read of it");
        assert!(line.halted.is_some() && line.away().is_none() && !line.gone);
        assert_eq!(rig.rows_of().len(), 3);
        rig.forget();
        rig.ask(Reading::MoreOf(result, 1));
        assert!(rig.result().is_loading(), "it is asked for");
        rig.settle();
        // The answer is the same, and the other target is left alone.
        assert_eq!((rig.sent(), rig.rows_of().len()), (0, 3));
        let lines = rig.result().lines();
        assert!(lines[1].halted.is_some() && lines[0].halted.is_none());
    }

    #[test]
    fn asks_anew_before_a_large_read_with_the_targets_that_are_left() {
        covers!("CON-136", "PRD-015");
        for first in [false, true] {
            let (mut rig, result, second) = on_two(12);
            rig.set("safety.large_read_items", 5);
            rig.settle();
            rig.forget();
            rig.read(Reading::Refresh(result));
            let question = rig.front.firestore.question(Some(result)).unwrap();
            assert_eq!((question.targets, question.read.items), (2, 20));
            let (gone, name, left) = if first {
                (rig.connection.clone(), "Here", second)
            } else {
                (second, "Second", rig.connection.clone())
            };
            removes(&mut rig, gone, name);
            let question = rig.front.firestore.question(Some(result)).unwrap();
            assert_eq!((question.targets, question.read.items), (1, 10), "{first}");
            assert_eq!(question.spot.connection, left);
            assert_eq!(queries(&rig), 0, "nothing is read to ask");
            rig.read(Reading::Answer(question.asker, true));
            assert_eq!((queries(&rig), rig.rows_of().len()), (1, 10), "{first}");
            assert!(rig.front.firestore.question(Some(result)).is_none());
        }
    }

    #[test]
    fn is_left_out_of_an_open_question_until_it_is_back() {
        covers!("LOC-015", "PRD-015");
        let (mut rig, result, second) = on_two(12);
        rig.set("safety.large_read_items", 5);
        rig.settle();
        rig.forget();
        rig.read(Reading::Refresh(result));
        let asked = |rig: &Rig| {
            let question = rig.front.firestore.question(Some(result)).unwrap();
            (question.targets, question.read.items)
        };
        rig.front.connections.lose_one(&second);
        rig.settle();
        assert_eq!(asked(&rig), (1, 10));
        // With none of them there it waits as it is.
        rig.front.connections.lose(true);
        rig.settle();
        assert_eq!(asked(&rig), (1, 10));
        found_again(&mut rig);
        assert_eq!((asked(&rig), queries(&rig)), ((2, 20), 0));
    }

    #[test]
    fn of_the_first_target_that_is_removed_leaves_the_others_open() {
        covers!("CON-136");
        let (mut rig, result, second) = on_two(3);
        let engine = rig.engine.by(Caller::Interface);
        let params = RemoveParams {
            connection: rig.connection.clone(),
        };
        let _removing = engine.call_confirming::<Remove>(params, vec!["Here".to_owned()]);
        rig.settle();
        assert_eq!((rig.front(), rig.rows_of().len()), (result, 3));
        assert!(rig.result().lines()[0].gone && !rig.result().lines()[1].gone);
        let tab = rig.front.workspace.tab(result).unwrap();
        assert_eq!(tab.visit().place.connection, second);
        assert_eq!(rig.front.shown().unwrap().name, "Second");
        rig.forget();
        rig.read(Reading::Refresh(result));
        assert_eq!((rig.sent(), rig.rows_of().len()), (1, 3));
        // With the last of them the tab goes.
        let engine = rig.engine.by(Caller::Interface);
        let params = RemoveParams { connection: second };
        let _removing = engine.call_confirming::<Remove>(params, vec!["Second".to_owned()]);
        rig.settle();
        assert!(rig.front.workspace.tab(result).is_none());
    }

    #[test]
    fn is_skipped_with_the_reason_where_a_saved_query_runs_and_leaves_no_other_in_its_place() {
        covers!("LOC-015", "FS-056", "FS-212");
        let (mut rig, _, second) = on_two(3);
        let of = |connection: &str| DatabaseParams {
            connection: connection.to_owned(),
            database: DEFAULT.to_owned(),
        };
        let save = |rig: &Rig, scope: ScopeParams| {
            let query = json!({"firecraft": "query", "formatVersion": 1, "parent": "",
                "structuredQuery": {"from": [{"collectionId": "orders"}]}});
            rig.call::<Save>(SaveParams {
                name: Some(String::from("Both")),
                scope: Some(scope),
                query: Some(query),
                ..Default::default()
            })
            .id
        };
        let both = vec![of(&second), of(&rig.connection)];
        let id = save(&rig, ScopeParams::Databases(both));
        let alone = save(&rig, ScopeParams::Connection(second.clone()));
        rig.read(Reading::Library(LibraryDeed::ReadAgain));
        let place_of = |rig: &Rig, id: &str| {
            let library = &rig.front.firestore.library;
            no_place(library.query(id).unwrap(), &rig.front.connections)
        };
        let place = |rig: &Rig| place_of(rig, &id);
        rig.read(Reading::Open(Spot::database(&second, DEFAULT).at("orders")));
        rig.front.connections.lose_one(&second);
        rig.settle();
        assert!(place(&rig).is_none(), "one of them is there");
        assert!(place_of(&rig, &alone).unwrap().why().starts_with(PART));
        rig.forget();
        rig.read(Reading::Library(LibraryDeed::RunOnScope(id.clone())));
        let choosing = rig.front.firestore.choosing.as_ref().unwrap();
        let (listed, _) = choosing.databases.listed();
        let why = listed.iter().find_map(|(_, pick)| pick.why_not.clone());
        let why = why.unwrap();
        assert!(why.starts_with(&format!("Skipped. {PART}")), "{why}");
        rig.read(Reading::RunOnTargets(false));
        // The database in front is one that it is saved for: no other is read in its place, and
        // where to run it is asked.
        let open = |run| {
            let id = id.clone();
            Reading::Library(LibraryDeed::OpenSaved { id, run })
        };
        rig.read(open(false));
        let problem = rig.front.firestore.library.problem.take().unwrap();
        assert!(problem.message.contains(PART), "{}", problem.message);
        rig.read(open(true));
        assert!(rig.front.firestore.choosing.is_some());
        rig.read(Reading::RunOnTargets(false));
        assert_eq!(rig.sent(), 0);
        // With none of them there, it says why, and not that they are gone.
        rig.front.connections.lose(true);
        rig.settle();
        let why = place(&rig).unwrap().why();
        assert_eq!(why, WHOLE);
    }

    #[test]
    fn keeps_the_page_size_and_the_question_for_a_key_that_are_of_it() {
        covers!("LOC-015", "UX-024");
        for whole in [false, true] {
            let mut rig = Rig::with_users(1);
            let tab = rig.open("users");
            let id = rig.connection.clone();
            let view = rig.front.connections.get(&id).unwrap().clone();
            rig.front.saving.target = Some(view);
            rig.front.connections.lose(whole);
            let _ = rig.front.firestore.set_page_size(tab, Some(20));
            rig.settle();
            let detail = &rig.front.workspace.tab(tab).unwrap().visit().detail;
            assert_eq!(detail.page_size, Some(20));
            assert!(rig.front.saving.target.is_some());
        }
    }

    #[test]
    fn keeps_the_name_and_the_databases_that_its_tabs_are_told_by() {
        covers!("LOC-015");
        let mut rig = Rig::new();
        let id = rig.connection.clone();
        rig.act(Action::OpenConnection(id.clone()));
        let tab = rig.front.workspace.focused_tab().unwrap().id();
        let spot = rig.root();
        for whole in [false, true] {
            assert_eq!(rig.front.automatic_title(tab), "Here");
            assert_eq!(rig.front.other_databases(&spot), None);
            rig.front.connections.lose(whole);
            rig.settle();
        }
        assert_eq!(rig.front.automatic_title(tab), "Here");
        assert_eq!(rig.front.other_databases(&spot), None);
        // Nothing is said of the databases of one that nothing is known of.
        let unknown = Spot::database("unknown", DEFAULT);
        assert_eq!(rig.front.other_databases(&unknown), None);
    }

    #[test]
    fn has_no_large_read_agreed_to() {
        covers!("LOC-015", "PRD-015");
        let (mut rig, result, second) = on_two(35);
        rig.set("safety.large_read_items", 15);
        rig.settle();
        rig.read(Reading::MoreOf(result, 1));
        let asker = |rig: &Rig| {
            let question = rig.front.firestore.question(Some(result));
            question.map(|question| question.asker)
        };
        let asked = asker(&rig).unwrap();
        rig.front.connections.lose_one(&second);
        rig.settle();
        refuses(&mut rig, Reading::Answer(asked.clone(), true), PART);
        assert_eq!(rig.rows_of().len(), 20);
        // It is asked still, and can be declined.
        assert!(asker(&rig).is_some());
        rig.read(Reading::Answer(asked, false));
        assert!(asker(&rig).is_none());
        assert_eq!((rig.sent(), rig.rows_of().len()), (0, 20));
    }

    #[test]
    fn says_why_nothing_is_asked_of_an_ordinary_tab() {
        covers!("LOC-015");
        for (whole, why) in [(false, PART), (true, WHOLE)] {
            let mut rig = Rig::with_users(60);
            let tab = rig.open("users");
            let users = rig.root().at("users");
            let id = rig.connection.clone();
            rig.front.connections.lose(whole);
            for reading in [
                Reading::Refresh(tab),
                Reading::MoreInTab(tab),
                Reading::Again(tab),
                Reading::Run(tab),
                Reading::Load(tab),
                Reading::Calculate(tab),
                Reading::CountShown(tab),
                Reading::ChooseTargets(tab),
                Reading::ShowMissing(tab, true),
                Reading::Count(users.clone()),
                Reading::Open(users.at("teams")),
                Reading::OpenInNewTab(users.clone()),
                Reading::OpenTyped(Spot::database(&id, "typed")),
                Reading::OpenGroup(users.clone()),
                Reading::Toggle(rig.root()),
                Reading::List(users.clone(), None),
                Reading::Browse(id.clone()),
                Reading::ToggleService(id.clone()),
                Reading::ListDatabases(id.clone()),
                Reading::Library(LibraryDeed::SaveNow(tab)),
            ] {
                refuses(&mut rig, reading, why);
                assert_eq!(rig.ids(tab).len(), 50);
            }
            // What the tab has loaded is looked at all the same, and nothing else.
            rig.forget();
            let peek = |id: &str| Reading::Peek {
                spot: users.at(format!("users/{id}")),
                line: None,
                told: true,
            };
            rig.read(peek("u0001"));
            let shown = rig.front.firestore.peek().unwrap().shown_document();
            assert!(shown.unwrap().row().is_some());
            assert_eq!(rig.sent(), 0);
            rig.read(Reading::ClosePeek);
            refuses(&mut rig, peek("u0055"), why);

            found_again(&mut rig);
            rig.read(Reading::MoreInTab(tab));
            assert_eq!(rig.ids(tab).len(), 60);
        }
    }

    #[test]
    fn says_why_nothing_is_done_with_the_connection_itself() {
        covers!("LOC-015");
        for (whole, why) in [(false, PART), (true, WHOLE)] {
            let mut rig = Rig::with_users(1);
            let tab = rig.open("users");
            let id = rig.connection.clone();
            rig.front.connections.lose(whole);
            rig.settle();
            rig.forget();
            for action in [
                Action::TestConnection(id.clone()),
                Action::ConnectionSettings(id.clone()),
                Action::DuplicateConnection(id.clone()),
                Action::RemoveConnection(id.clone()),
                Action::Move(id.clone(), Move::Up),
                Action::MoveToGroup(id.clone()),
                Action::RemoveCredential(id.clone()),
                Action::GiveCredential(id.clone()),
                Action::AddProjectWith(id.clone()),
                Action::SaveKey(id.clone()),
                Action::SetDatabase(tab, "other".to_owned()),
                Action::SetConnection(tab, id.clone()),
                Action::NewTabAt(rig.root()),
            ] {
                rig.news();
                let what = format!("{action:?}");
                rig.act(action);
                let news = rig.news();
                assert_eq!(news.len(), 1, "{what}");
                assert!(news[0].text.contains(why), "{what}: {}", news[0].text);
            }
            assert_eq!(rig.sent(), 0);
        }
    }

    #[test]
    fn is_not_called_a_document_that_went() {
        covers!("LOC-015");
        // The engine may know it before the list does.
        let unknown = Error::new(Category::NotFound, error_code!("connections.unknown"));
        let next = refusal(&unknown, "", Sought::Listing).next_step;
        assert!(next.starts_with("Its connection cannot be read"), "{next}");
    }
}
