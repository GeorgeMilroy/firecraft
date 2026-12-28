//! A later page of one of several targets is read as its database was when the first page of that
//! target was. What FireCraft itself changed there since then stays changed (FS-011, FS-205), and
//! no other target takes it for its own.

#[cfg(test)]
mod a_later_page_of_a_target {
    use std::sync::Arc;
    use std::time::Duration;

    use firecraft_model::firestore::query::FieldOperator;
    use firecraft_model::firestore::{DocumentPath, Timestamp};

    use super::super::*;
    use crate::app::front::firestore::many::Among;
    use crate::app::front::firestore::query::form::Operator;
    use crate::app::front::firestore::several::Line;
    use crate::app::front::firestore::several::goal::{Goal, Way};
    use crate::app::front::firestore::versions::Version;
    use crate::app::front::firestore::writing::{Answer, Landed, Now, WriteDeed};
    use crate::data_views::editors::Draft;
    use crate::data_views::rows::Mark;
    use crate::tokens::data::{REMEMBERED_CHANGE_BYTES, REMEMBERED_CHANGES};

    const DEFAULT: &str = "(default)";

    /// What a row says: its ID, its number and its mark.
    type Shown = (String, Option<Value>, Option<Mark>);

    /// `orders` with the same documents in two databases, those of the second without a field, and
    /// the tab of the collection in the first.
    fn alike(count: usize) -> (Rig, TabId) {
        let (mut rig, tab) = Rig::with_two_databases(count, 0);
        for at in 0..count {
            rig.put_in("other", &format!("orders/a{at:04}"));
        }
        let connection = rig.connection.clone();
        rig.knows_other(&connection);
        (rig, tab)
    }

    /// The result of all of them, of which the first ten of each are read.
    fn results(count: usize) -> (Rig, TabId, TabId) {
        let (mut rig, tab) = alike(count);
        let result = rig.run_on(tab, &[DEFAULT, "other"]);
        rig.forget();
        (rig, tab, result)
    }

    /// The rows of the target `at`.
    fn rows_in(rig: &Rig, result: TabId, at: usize) -> Vec<Shown> {
        let several = rig.front.firestore.several(result).unwrap();
        let of_it = |row: &usize| several.target_of(*row).is_some_and(|(line, _)| line == at);
        let rows = (0..several.rows().len()).filter(of_it);
        rows.map(|row| several.rows().get(row).unwrap())
            .map(|row| (row.id.clone(), row.fields.get("n").cloned(), row.mark))
            .collect()
    }

    fn row_in(rig: &Rig, result: TabId, at: usize, id: &str) -> Option<Shown> {
        let rows = rows_in(rig, result, at);
        rows.into_iter().find(|row| row.0 == id)
    }

    /// The first `count` documents of the second database, as nothing ever changed them.
    fn untouched(count: usize) -> Vec<Shown> {
        let ids = (0..count).map(|at| format!("a{at:04}"));
        ids.map(|id| (id, None, None)).collect()
    }

    fn order(rig: &Rig, id: &str) -> Spot {
        rig.root().at(format!("orders/{id}"))
    }

    /// The tab of the document `id` in the first database.
    fn beside(rig: &mut Rig, id: &str) -> TabId {
        let spot = order(rig, id);
        rig.read(Reading::OpenInNewTab(spot));
        rig.front.firestore_tab().unwrap().0
    }

    fn sets(rig: &mut Rig, id: &str, n: i64) {
        let tab = beside(rig, id);
        let edit = rig.edit(tab, &order(rig, id));
        rig.types(edit, "n", Draft::Integer(n.to_string()));
        rig.send(edit);
        let held = rig.held(&format!("orders/{id}")).unwrap();
        assert_eq!(held["n"], json!({"integerValue": n.to_string()}), "{id}");
    }

    fn deletes(rig: &mut Rig, id: &str) {
        let tab = beside(rig, id);
        let spot = order(rig, id);
        rig.write(WriteDeed::Delete(tab, vec![spot], Among::Picked, 0, None));
        rig.agree();
        assert!(rig.held(&format!("orders/{id}")).is_none(), "{id}");
    }

    /// `tab` is the one of the collection.
    fn adds(rig: &mut Rig, tab: TabId, id: &str) {
        rig.act(Action::ShowTab(tab));
        rig.write(WriteDeed::Create(tab, rig.root().at("orders")));
        rig.making().unwrap().set_id(String::from(id));
        rig.answer_sheet(Answer::Yes);
        assert!(rig.held(&format!("orders/{id}")).is_some(), "{id}");
    }

    fn undoes(rig: &mut Rig) {
        rig.undo_last();
        rig.agree();
    }

    /// Changes more documents of the first database than are remembered, none of which is shown, at
    /// the time when the one at `path` was changed.
    fn loses(rig: &mut Rig, result: TabId, path: &str) {
        let updated = {
            let documents = rig.network.documents.lock().unwrap();
            documents.update_time(DEFAULT, path).unwrap()
        };
        let version = Arc::new(Version {
            fields: Default::default(),
            created: None,
            updated: Timestamp::parse_rfc3339(&updated).unwrap(),
        });
        let root = rig.root();
        let several = rig.front.firestore.results.get_mut(&result).unwrap();
        for at in 0..REMEMBERED_CHANGES {
            let path = format!("orders/z{at:05}");
            let spot = root.at(&path);
            let path = DocumentPath::from_text(&path).unwrap();
            several.landed(&spot, &path, Some(&version), None);
            assert!(several.changes_kept(0) <= REMEMBERED_CHANGES);
        }
        assert_eq!(several.changes_kept(0), 0);
    }

    fn whole(number: i64) -> Option<Value> {
        Some(Value::Integer(number))
    }

    #[test]
    fn has_a_document_as_it_was_changed_since_the_first() {
        covers!("FS-205", "FS-011");
        let (mut rig, _, result) = results(25);
        sets(&mut rig, "a0012", 7_777);
        rig.read(Reading::MoreOf(result, 0));
        rig.read(Reading::MoreOf(result, 1));
        let row = row_in(&rig, result, 0, "a0012").unwrap();
        assert_eq!((row.1, row.2), (whole(7_777), None));
        assert_eq!(rows_in(&rig, result, 1), untouched(20));
    }

    #[test]
    fn has_a_document_that_was_deleted_since_the_first_marked() {
        covers!("FS-205", "FS-011");
        let (mut rig, _, result) = results(25);
        deletes(&mut rig, "a0013");
        rig.read(Reading::MoreOf(result, 0));
        rig.read(Reading::MoreOf(result, 1));
        let row = row_in(&rig, result, 0, "a0013").unwrap();
        assert_eq!((row.1, row.2), (whole(13), Some(Mark::Deleted)));
        let line = &rig.front.firestore.several(result).unwrap().lines()[0];
        assert_eq!((line.rows(), line.loaded()), (20, 19));
        assert_eq!(rows_in(&rig, result, 1), untouched(20));
    }

    #[test]
    fn has_a_document_that_was_created_since_the_first_in_its_place() {
        covers!("FS-205", "FS-011");
        let (mut rig, tab, result) = results(25);
        // One among the first ten, one of the next page, and one of the page after that.
        adds(&mut rig, tab, "a0004-new");
        adds(&mut rig, tab, "a0014-new");
        adds(&mut rig, tab, "a0022-new");
        assert_eq!(rows_in(&rig, result, 0).len(), 11);
        rig.read(Reading::MoreOf(result, 0));
        rig.read(Reading::MoreOf(result, 1));
        let ids = |rig: &Rig| -> Vec<String> {
            let rows = rows_in(rig, result, 0).into_iter();
            rows.map(|row| row.0).collect()
        };
        let place = |rig: &Rig, id: &str| ids(rig).iter().position(|it| it == id);
        assert_eq!(ids(&rig).len(), 22);
        assert_eq!(place(&rig, "a0004-new"), Some(5));
        assert_eq!(place(&rig, "a0014-new"), Some(16));
        assert_eq!(place(&rig, "a0022-new"), None, "it is of a later page");
        rig.read(Reading::MoreOf(result, 0));
        assert_eq!((ids(&rig).len(), place(&rig, "a0022-new")), (28, Some(25)));
        assert!(ids(&rig).is_sorted());
        assert_eq!(rows_in(&rig, result, 1), untouched(20));
    }

    #[test]
    fn has_what_was_undone_as_it_is_after_it() {
        covers!("FS-205", "FS-011");
        let (mut rig, tab, result) = results(25);
        sets(&mut rig, "a0012", 7_777);
        undoes(&mut rig);
        deletes(&mut rig, "a0013");
        undoes(&mut rig);
        adds(&mut rig, tab, "a0014-new");
        undoes(&mut rig);
        assert!(rig.held("orders/a0014-new").is_none());
        // One more, which the undo of another leaves as it was changed.
        sets(&mut rig, "a0015", 5_555);
        sets(&mut rig, "a0016", 6_666);
        undoes(&mut rig);
        rig.read(Reading::MoreOf(result, 0));
        let rows = rows_in(&rig, result, 0);
        assert_eq!(rows.len(), 20);
        for (at, row) in rows.iter().enumerate() {
            let number = if at == 15 {
                5_555
            } else {
                i64::try_from(at).unwrap()
            };
            assert_eq!(*row, (format!("a{at:04}"), whole(number), None));
        }
    }

    #[test]
    fn has_what_was_changed_while_another_target_was_read_alone() {
        covers!("FS-205", "FS-011", "FS-012");
        let (mut rig, tab) = alike(35);
        // The first run is stopped, so that each is read by itself.
        rig.act(Action::ShowTab(tab));
        rig.read(Reading::ChooseTargets(tab));
        rig.choose_databases(&[DEFAULT, "other"]);
        rig.ask(Reading::RunOnTargets(true));
        let result = rig.front();
        rig.ask(Reading::Stop(result));
        rig.settle();
        rig.read(Reading::ReadTarget(result, 0));
        assert_eq!(rows_in(&rig, result, 0).len(), 10);
        sets(&mut rig, "a0012", 7_777);
        deletes(&mut rig, "a0013");
        rig.read(Reading::ReadTarget(result, 1));
        assert_eq!(rows_in(&rig, result, 1), untouched(10));
        // What was read of the first stays, and what was changed of it is still known.
        adds(&mut rig, tab, "a0014-new");
        rig.read(Reading::MoreOf(result, 0));
        rig.read(Reading::MoreOf(result, 1));
        assert_eq!(row_in(&rig, result, 0, "a0012").unwrap().1, whole(7_777));
        let gone = row_in(&rig, result, 0, "a0013").unwrap();
        assert_eq!(gone.2, Some(Mark::Deleted));
        assert!(row_in(&rig, result, 0, "a0014-new").is_some());
        assert_eq!(rows_in(&rig, result, 1), untouched(20));
    }

    #[test]
    fn has_what_was_changed_since_the_refresh_and_nothing_of_before() {
        covers!("FS-205", "FS-011", "FS-012");
        let (mut rig, tab, result) = results(35);
        sets(&mut rig, "a0012", 7_777);
        deletes(&mut rig, "a0013");
        adds(&mut rig, tab, "a0014-new");
        rig.read(Reading::Refresh(result));
        // Another client's change, which only the next refresh can bring.
        rig.other_writes("orders/a0012", json!({"n": {"integerValue": "1"}}));
        sets(&mut rig, "a0015", 5_555);
        deletes(&mut rig, "a0016");
        rig.read(Reading::MoreOf(result, 0));
        rig.read(Reading::MoreOf(result, 1));
        let rows = rows_in(&rig, result, 0);
        assert_eq!(rows.len(), 20);
        assert!(row_in(&rig, result, 0, "a0013").is_none());
        assert_eq!(row_in(&rig, result, 0, "a0012").unwrap().1, whole(7_777));
        assert_eq!(row_in(&rig, result, 0, "a0015").unwrap().1, whole(5_555));
        let gone = row_in(&rig, result, 0, "a0016").unwrap();
        assert_eq!(gone.2, Some(Mark::Deleted));
        assert_eq!(rows_in(&rig, result, 1), untouched(20));
        rig.read(Reading::Refresh(result));
        assert_eq!(row_in(&rig, result, 0, "a0012").unwrap().1, whole(1));
        assert!(row_in(&rig, result, 0, "a0016").is_none());
    }

    #[test]
    fn goes_on_after_a_refused_refresh_where_what_stayed_of_it_ends() {
        covers!("FS-012", "FS-205", "FS-011");
        for (answered, stops) in [(0, false), (1, false), (0, true)] {
            let (mut rig, _, result) = results(45);
            rig.read(Reading::MoreOf(result, 0));
            rig.read(Reading::MoreOf(result, 1));
            sets(&mut rig, "a0002", 2_222);
            sets(&mut rig, "a0022", 7_777);
            deletes(&mut rig, "a0023");
            rig.act(Action::ShowTab(result));
            let shown = |rig: &Rig| [0, 1].map(|at| rows_in(rig, result, at));
            let before = shown(&rig);
            if stops {
                rig.ask(Reading::Refresh(result));
                rig.ask(Reading::Stop(result));
                rig.settle();
            } else {
                rig.refuse_after(answered);
                rig.read(Reading::Refresh(result));
                rig.answer_all();
            }
            assert_eq!(shown(&rig), before, "{answered} {stops}");
            let several = rig.front.firestore.several(result).unwrap();
            assert_eq!(several.changes_kept(0), 3);
            if !stops {
                for line in several.lines() {
                    let halted = line.halted.as_ref().unwrap();
                    assert!(line.is_before() && line.has_next());
                    assert_eq!(halted.why, Why::Refused);
                    assert!(halted.report.message.contains("not read again"));
                }
                assert_eq!(several.counted(), (0, 2));
            }
            rig.read(Reading::MoreOf(result, 0));
            rig.read(Reading::MoreOf(result, 1));
            let rows = rows_in(&rig, result, 0);
            assert_eq!((rows.len(), &rows[..20]), (30, &before[0][..]));
            assert_eq!(rows[22].1, whole(7_777));
            assert_eq!(rows[23].2, Some(Mark::Deleted));
            assert_eq!(rows_in(&rig, result, 1), untouched(30));
        }
    }

    #[test]
    fn stays_when_it_alone_is_refused() {
        covers!("FS-012");
        let (mut rig, _, result) = results(25);
        // One of them is answered, its first page being all that is asked of it.
        rig.refuse_after(1);
        rig.read(Reading::Refresh(result));
        rig.answer_all();
        let several = rig.front.firestore.several(result).unwrap();
        let before: Vec<bool> = several.lines().iter().map(Line::is_before).collect();
        assert_eq!(before.iter().filter(|it| **it).count(), 1);
        let refused = before.iter().position(|it| *it).unwrap();
        assert!(several.lines()[refused].halted.is_some());
        assert!(several.lines()[1 - refused].halted.is_none());
        assert_eq!(rows_in(&rig, result, 0).len(), 10);
        assert_eq!(rows_in(&rig, result, 1), untouched(10));
        rig.read(Reading::ReadTarget(result, refused));
        let several = rig.front.firestore.several(result).unwrap();
        let clean = |line: &Line| !line.is_before() && line.halted.is_none();
        assert!(several.lines().iter().all(clean));
    }

    #[test]
    fn of_a_query_says_what_it_finds_no_more_and_leaves_what_is_new_to_the_server() {
        covers!("FS-205", "FS-011");
        let (mut rig, tab) = alike(35);
        rig.act(Action::ShowTab(tab));
        let above = Operator::Compares(FieldOperator::GreaterThan);
        rig.only(tab, "n", above, Draft::Integer(String::from("5")));
        rig.read(Reading::Run(tab));
        let result = rig.run_on(tab, &[DEFAULT, "other"]);
        assert_eq!(rows_in(&rig, result, 0).len(), 10);
        sets(&mut rig, "a0018", 1);
        sets(&mut rig, "a0019", 7_777);
        deletes(&mut rig, "a0020");
        adds(&mut rig, tab, "a0021-new");
        rig.read(Reading::MoreOf(result, 0));
        assert_eq!(rows_in(&rig, result, 0).len(), 20);
        let row = |id: &str| {
            let row = row_in(&rig, result, 0, id).unwrap();
            (row.1, row.2)
        };
        assert_eq!(row("a0018"), (whole(1), Some(Mark::Unmatched)));
        assert_eq!(row("a0019"), (whole(7_777), None));
        assert_eq!(row("a0020"), (whole(20), Some(Mark::Deleted)));
        assert!(row_in(&rig, result, 0, "a0021-new").is_none());
    }

    #[test]
    fn that_broke_off_is_read_again_with_what_was_changed_meanwhile() {
        covers!("FS-205", "FS-011");
        let (mut rig, tab, result) = results(35);
        rig.mood(Mood::Breaks(5));
        rig.read(Reading::MoreOf(result, 0));
        rig.mood(Mood::Answers);
        assert_eq!(rows_in(&rig, result, 0).len(), 15);
        sets(&mut rig, "a0012", 7_777);
        deletes(&mut rig, "a0017");
        adds(&mut rig, tab, "a0011-new");
        assert_eq!(row_in(&rig, result, 0, "a0012").unwrap().1, whole(7_777));
        rig.read(Reading::MoreOf(result, 0));
        let rows = rows_in(&rig, result, 0);
        assert_eq!((rows.len(), rows[12].0.as_str()), (26, "a0011-new"));
        assert_eq!(rows[13].1, whole(7_777));
        assert_eq!(rows[18].2, Some(Mark::Deleted));
        assert_eq!(rows_in(&rig, result, 1), untouched(10));
    }

    #[test]
    fn has_what_was_changed_while_it_was_on_its_way() {
        covers!("FS-205", "FS-011", "FS-012");
        let (mut rig, tab, result) = results(35);
        for reading in [Reading::MoreOf(result, 0), Reading::Refresh(result)] {
            rig.ask(reading);
            rig.spawner.run_until_stalled();
            // The answer is there, and was not taken in yet.
            let updated = Timestamp::parse_rfc3339("2026-12-22T00:00:00Z").unwrap();
            let version = Arc::new(Version {
                fields: [(String::from("n"), Value::Integer(7_777))]
                    .into_iter()
                    .collect(),
                created: None,
                updated,
            });
            let several = rig.front.firestore.results.get_mut(&result).unwrap();
            // Read once more, and not there.
            let missed = Some(updated);
            for (id, now) in [
                ("a0012", Some(&version)),
                ("a0013", None),
                ("a0014-new", Some(&version)),
            ] {
                let path = format!("orders/{id}");
                let spot = Spot::database(&rig.connection, DEFAULT).at(&path);
                let path = DocumentPath::from_text(&path).unwrap();
                several.landed(&spot, &path, now, missed);
            }
            several.settle_landed();
            rig.settle();
            rig.act(Action::ShowTab(result));
            assert_eq!(rows_in(&rig, result, 0).len(), 21);
            assert_eq!(row_in(&rig, result, 0, "a0012").unwrap().1, whole(7_777));
            let gone = row_in(&rig, result, 0, "a0013").unwrap();
            assert_eq!(gone.2, Some(Mark::Deleted));
            assert!(row_in(&rig, result, 0, "a0014-new").is_some());
            assert!(row_in(&rig, result, 1, "a0014-new").is_none());
        }
        let _ = tab;
    }

    #[test]
    fn keeps_a_document_that_was_written_anew_when_an_older_deletion_is_told_late() {
        covers!("FS-205");
        // Whether the changes are remembered for the page that may follow, or were too many.
        for too_many in [false, true] {
            let (mut rig, _, result) = results(25);
            let time = |at: &str| Timestamp::parse_rfc3339(at).unwrap();
            let version = Version {
                fields: Default::default(),
                created: None,
                updated: time("2026-12-23T00:00:00Z"),
            };
            let mut lands = |id: &str, now| {
                let news = landed(&rig, id, now);
                rig.front.firestore.land(news);
                rig.settle();
                row_in(&rig, result, 0, id).map(|row| row.2)
            };
            let is = || Now::Is(version.clone());
            assert_eq!(lands("a0001", is()), Some(None));
            let older = Now::Gone(Some(time("2026-12-22T00:00:00Z")));
            assert_eq!(lands("a0001", older), Some(None));
            let of_it = || Now::Gone(Some(version.updated));
            assert_eq!(lands("a0001", of_it()), Some(Some(Mark::Deleted)));
            for at in 0..if too_many { REMEMBERED_CHANGES } else { 0 } {
                lands(
                    &format!("z{at}"),
                    Now::Gone(Some(time("2026-12-22T00:00:00Z"))),
                );
            }
            // Nor does what it was before come back when that is told late.
            assert_eq!(lands("a0001", is()), Some(Some(Mark::Deleted)));
            // Not even one that was never shown.
            assert_eq!(lands("a0001-new", of_it()), None);
            assert_eq!(lands("a0001-new", is()), None);
            // Nor one that the page did not find that was read after it was written.
            let before = |at: &str| {
                Now::Is(Version {
                    updated: time(at),
                    ..version.clone()
                })
            };
            assert_eq!(lands("a0002-new", before("2026-12-18T00:00:00Z")), None);
            assert_eq!(
                lands("a0002-new", before("2026-12-20T00:00:00Z")),
                Some(None)
            );
            let updated = time("2026-12-24T00:00:00Z");
            let later = Now::Is(Version {
                updated,
                ..version.clone()
            });
            assert_eq!(lands("a0001", later), Some(None));
            let several = rig.front.firestore.several(result).unwrap();
            assert_eq!(several.changes_kept(0) == 0, too_many);
        }
    }

    #[test]
    fn has_a_document_that_was_written_anew_after_an_earlier_read_missed_it() {
        covers!("FS-205", "FS-012");
        let (mut rig, _, result) = results(25);
        // Another client writes it anew, and the refresh that finds it is on its way.
        rig.other_writes("orders/a0001", json!({"n": {"integerValue": "4444"}}));
        rig.ask(Reading::Refresh(result));
        rig.spawner.run_until_stalled();
        let spot = order(&rig, "a0001");
        let path = DocumentPath::from_text("orders/a0001").unwrap();
        let several = rig.front.firestore.results.get_mut(&result).unwrap();
        // A read that was made before it was written says that it was not there then.
        let missed = Timestamp::parse_rfc3339("2026-12-21T10:00:00Z").ok();
        several.landed(&spot, &path, None, missed);
        several.settle_landed();
        assert_eq!(
            row_in(&rig, result, 0, "a0001").unwrap().2,
            Some(Mark::Deleted)
        );
        rig.settle();
        let row = row_in(&rig, result, 0, "a0001").unwrap();
        assert_eq!((row.1, row.2), (whole(4_444), None));
    }

    #[test]
    fn has_nothing_of_what_was_changed_under_the_same_name_in_another_connection() {
        covers!("FS-205");
        let (mut rig, tab) = Rig::with_two_databases(25, 0);
        let _ = rig.add_emulator("second-project", "Second");
        rig.settle();
        let result = rig.run_on(tab, &[DEFAULT]);
        let first = &rig.result().lines()[0].goal.connection;
        assert_eq!((first, rig.result().lines().len()), (&rig.connection, 2));
        sets(&mut rig, "a0002", 2_222);
        sets(&mut rig, "a0012", 7_777);
        deletes(&mut rig, "a0013");
        adds(&mut rig, tab, "a0004-new");
        adds(&mut rig, tab, "a0014-new");
        rig.read(Reading::MoreOf(result, 0));
        rig.read(Reading::MoreOf(result, 1));
        assert_eq!(rows_in(&rig, result, 0).len(), 22);
        // The Firestore of the tests has the same documents for both, which were read before.
        let as_read = (0..20).map(|at| (format!("a{at:04}"), whole(at), None));
        assert_eq!(rows_in(&rig, result, 1), as_read.collect::<Vec<_>>());
    }

    #[test]
    fn has_a_change_in_each_target_that_reads_the_document() {
        covers!("FS-205");
        let (mut rig, tab) = alike(25);
        rig.put(
            "users/ada/orders/a0012",
            json!({"n": {"integerValue": "1"}}),
        );
        rig.act(Action::ShowTab(tab));
        rig.read(Reading::ChooseTargets(tab));
        rig.choose_databases(&[DEFAULT]);
        let choosing = rig.front.firestore.choosing.as_mut().unwrap();
        assert!(choosing.add_path("orders", true));
        rig.read(Reading::RunOnTargets(true));
        let result = rig.front();
        assert_eq!(rig.result().lines().len(), 2);
        sets(&mut rig, "a0012", 7_777);
        adds(&mut rig, tab, "a0014-new");
        for at in [0, 1] {
            rig.read(Reading::MoreOf(result, at));
            rig.read(Reading::MoreOf(result, at));
        }
        assert_eq!(row_in(&rig, result, 0, "a0012").unwrap().1, whole(7_777));
        assert!(row_in(&rig, result, 0, "a0014-new").is_some());
        let of_group = |id: &str| row_in(&rig, result, 1, id);
        assert_eq!(of_group("orders/a0012").unwrap().1, whole(7_777));
        assert_eq!(of_group("users/ada/orders/a0012").unwrap().1, whole(1));
        // Whether a group has it is the server's to say.
        assert!(of_group("orders/a0014-new").is_none());
    }

    #[test]
    fn is_read_now_after_more_changes_than_are_kept_and_that_target_says_both_times() {
        covers!("FS-205", "FS-011");
        let (mut rig, tab, result) = results(35);
        sets(&mut rig, "a0012", 7_777);
        deletes(&mut rig, "a0013");
        adds(&mut rig, tab, "a0014-new");
        let kept = |rig: &Rig| {
            let several = rig.front.firestore.several(result).unwrap();
            (several.changes_kept(0), several.changes_kept(1))
        };
        assert_eq!(kept(&rig), (3, 0));
        loses(&mut rig, result, "orders/a0014-new");
        assert_eq!(kept(&rig), (0, 0));
        let several = rig.front.firestore.several(result).unwrap();
        assert!(
            several.lines()[0].two_times().is_none(),
            "nothing is of it yet"
        );
        rig.read(Reading::MoreOf(result, 0));
        rig.read(Reading::MoreOf(result, 1));
        assert_eq!(rows_in(&rig, result, 1), untouched(20));
        assert_eq!(row_in(&rig, result, 0, "a0012").unwrap().1, whole(7_777));
        assert!(row_in(&rig, result, 0, "a0013").is_none());
        assert!(row_in(&rig, result, 0, "a0014-new").is_some());
        let times = |rig: &Rig| {
            let lines = rig.front.firestore.several(result).unwrap().lines();
            let two = |line: &Line| line.two_times().map(|(first, last)| first != last);
            (two(&lines[0]), two(&lines[1]))
        };
        assert_eq!(times(&rig), (Some(true), None));
        // A refresh is of one time, and remembers again.
        rig.read(Reading::Refresh(result));
        assert_eq!(times(&rig), (None, None));
        sets(&mut rig, "a0030", 5_555);
        rig.read(Reading::MoreOf(result, 0));
        rig.read(Reading::MoreOf(result, 0));
        assert_eq!(row_in(&rig, result, 0, "a0030").unwrap().1, whole(5_555));
        assert_eq!(times(&rig), (None, None));
    }

    /// The document `id` of the database `of` is `version` now.
    fn lands(rig: &mut Rig, result: TabId, of: &str, id: &str, version: &Arc<Version>) {
        let path = format!("orders/{id}");
        let spot = Spot::database(&rig.connection, of).at(&path);
        let path = DocumentPath::from_text(&path).unwrap();
        let several = rig.front.firestore.results.get_mut(&result).unwrap();
        several.landed(&spot, &path, Some(version), None);
    }

    /// A version with a text of `size` bytes.
    fn of_size(size: usize) -> Arc<Version> {
        Arc::new(Version {
            fields: [(String::from("t"), Value::String("x".repeat(size)))]
                .into_iter()
                .collect(),
            created: None,
            updated: Timestamp::parse_rfc3339("2026-12-22T00:00:00Z").unwrap(),
        })
    }

    #[test]
    fn shares_the_bound_of_what_is_kept_with_the_other_targets() {
        covers!("FS-205", "FS-011");
        let kept = |rig: &Rig, result: TabId| {
            let several = rig.front.firestore.several(result).unwrap();
            (several.changes_kept(0), several.changes_kept(1))
        };
        // Too many together, though not of one of them.
        let (mut rig, _, result) = results(25);
        let small = of_size(1);
        let half = REMEMBERED_CHANGES / 2;
        for at in 0..half {
            lands(&mut rig, result, "other", &format!("z{at:04}"), &small);
            lands(&mut rig, result, DEFAULT, &format!("z{at:04}"), &small);
        }
        assert_eq!(kept(&rig, result), (half, half));
        lands(&mut rig, result, DEFAULT, "zz", &small);
        assert_eq!(kept(&rig, result), (0, half), "that with most goes");
        // Its next page is read as it is now, and that of the other at its own time.
        rig.other_writes("orders/a0000", json!({}));
        rig.read(Reading::MoreOf(result, 0));
        rig.read(Reading::MoreOf(result, 1));
        let lines = rig.front.firestore.several(result).unwrap().lines();
        assert!(lines[0].two_times().is_some() && lines[1].two_times().is_none());

        // Too large together: the few that are the largest go, and not the many small ones.
        let (mut rig, _, result) = results(25);
        for at in 0..20 {
            lands(&mut rig, result, DEFAULT, &format!("z{at:04}"), &small);
        }
        let size = 1_000_000;
        let large = of_size(size);
        let fit = REMEMBERED_CHANGE_BYTES / size;
        for at in 0..fit {
            lands(&mut rig, result, "other", &format!("z{at:04}"), &large);
        }
        assert_eq!(kept(&rig, result), (20, fit));
        lands(&mut rig, result, DEFAULT, "zz", &large);
        assert_eq!(kept(&rig, result), (21, 0));
    }

    #[test]
    fn lets_go_of_what_is_too_much_once_the_page_that_needs_it_ended() {
        covers!("FS-205", "FS-011");
        for stops in [false, true] {
            let (mut rig, _, result) = results(35);
            let version = of_size(1);
            let half = REMEMBERED_CHANGES / 2;
            for at in 0..half {
                lands(&mut rig, result, "other", &format!("z{at:04}"), &version);
            }
            rig.ask(Reading::MoreOf(result, 0));
            rig.spawner.run_until_stalled();
            for at in 0..=half {
                lands(&mut rig, result, DEFAULT, &format!("z{at:04}"), &version);
            }
            let kept = |rig: &Rig| {
                let several = rig.front.firestore.several(result).unwrap();
                (several.changes_kept(0), several.changes_kept(1))
            };
            assert_eq!(kept(&rig), (half + 1, half));
            if stops {
                rig.ask(Reading::Stop(result));
                assert_eq!(kept(&rig), (0, half));
            }
            rig.settle();
            assert_eq!(kept(&rig), (0, half));
        }
    }

    #[test]
    fn has_one_version_with_all_that_remember_it() {
        covers!("FS-205");
        let (mut rig, tab) = alike(25);
        rig.act(Action::ShowTab(tab));
        rig.read(Reading::ChooseTargets(tab));
        rig.choose_databases(&[DEFAULT]);
        let choosing = rig.front.firestore.choosing.as_mut().unwrap();
        assert!(choosing.add_path("orders", true));
        rig.read(Reading::RunOnTargets(true));
        let result = rig.front();
        let version = of_size(1);
        lands(&mut rig, result, DEFAULT, "a0012", &version);
        let several = rig.front.firestore.several(result).unwrap();
        assert_eq!((several.changes_kept(0), several.changes_kept(1)), (1, 1));
        let path = DocumentPath::from_text("orders/a0012").unwrap();
        let spot = order(&rig, "a0012");
        let collection = rig.front.firestore.collection_mut(tab).unwrap();
        collection.landed(&spot, &path, Some(&version), None);
        assert_eq!(collection.changes_kept(), 1);
        assert_eq!(Arc::strong_count(&version), 4);
    }

    #[test]
    fn has_nothing_put_in_that_was_gone_when_a_page_was_read_an_hour_after_the_first() {
        covers!("FS-205", "FS-011");
        let (mut rig, tab, result) = results(35);
        adds(&mut rig, tab, "a0014-new");
        // Another client deletes it, and changes something after that.
        let documents = || rig.network.documents.lock().unwrap();
        documents().remove(DEFAULT, "orders/a0014-new");
        rig.other_writes("orders/a0000", json!({}));
        // The clock of this device is a year before the server's here.
        rig.clock.advance(Duration::from_hours(24 * 400));
        for _ in 0..2 {
            rig.read(Reading::MoreOf(result, 0));
            let several = rig.front.firestore.several(result).unwrap();
            assert!(several.lines()[0].two_times().is_some());
            assert!(several.lines()[1].two_times().is_none());
            assert!(row_in(&rig, result, 0, "a0014-new").is_none());
        }
        assert_eq!(rows_in(&rig, result, 0).len(), 30);
    }

    #[test]
    fn that_was_stopped_has_what_was_created_in_it_once() {
        covers!("FS-205", "FS-011");
        for lost in [false, true] {
            let (mut rig, tab) = alike(450);
            rig.set("behavior.firestore_page_size", 200);
            rig.settle();
            let result = rig.run_on(tab, &[DEFAULT, "other"]);
            assert_eq!(rows_in(&rig, result, 0).len(), 200);
            sets(&mut rig, "a0000", 7_777);
            if lost {
                loses(&mut rig, result, "orders/a0000");
            }
            // More of the next page is there than is taken in at once when it is stopped.
            rig.ask(Reading::MoreOf(result, 0));
            rig.spawner.run_until_stalled();
            rig.front.follow();
            rig.read(Reading::Stop(result));
            let there = rows_in(&rig, result, 0).len();
            assert!(there > 230 && there < 400, "{there}");
            adds(&mut rig, tab, "a0210-new");
            rig.read(Reading::MoreOf(result, 0));
            let rows = rows_in(&rig, result, 0);
            let new = rows.iter().filter(|row| row.0 == "a0210-new");
            assert_eq!(new.count(), 1, "{lost}");
            assert!(rows.is_sorted_by_key(|row| row.0.clone()));
            assert_eq!(rows.len(), if lost { 400 } else { 401 });
            assert_eq!(rows_in(&rig, result, 1), untouched(200));
        }
    }

    #[test]
    fn takes_the_changes_of_its_own_connection_database_and_collections_alone() {
        covers!("FS-205");
        let goal = |way: Way| Goal {
            connection: String::from("one"),
            database: String::from(DEFAULT),
            way,
        };
        let group = |below: Option<&str>| {
            goal(Way::Group {
                id: String::from("orders"),
                below: below.map(String::from),
            })
        };
        let at_top = goal(Way::Collection(String::from("orders")));
        let nested = goal(Way::Collection(String::from("users/ada/orders")));
        let goals = [&at_top, &nested, &group(None), &group(Some("users/ada"))];
        let taken = |connection: &str, database: &str, path: &str| {
            let spot = Spot::database(connection, database).at(path);
            let path = DocumentPath::from_text(path).unwrap();
            goals.map(|goal| goal.can_hold(&spot, &path))
        };
        let none = [false; 4];
        assert_eq!(
            taken("one", DEFAULT, "orders/a"),
            [true, false, true, false]
        );
        assert_eq!(taken("two", DEFAULT, "orders/a"), none);
        assert_eq!(taken("one", "other", "orders/a"), none);
        assert_eq!(taken("one", DEFAULT, "users/a"), none);
        let below = "users/ada/orders/a";
        assert_eq!(taken("one", DEFAULT, below), [false, true, true, true]);
        assert_eq!(taken("two", DEFAULT, below), none);
        assert_eq!(taken("one", "other", below), none);
        let deeper = "users/ada/carts/b/orders/a";
        assert_eq!(taken("one", DEFAULT, deeper), [false, false, true, true]);
        let of_another = "users/adam/orders/a";
        assert_eq!(
            taken("one", DEFAULT, of_another),
            [false, false, true, false]
        );
        assert_eq!(taken("one", DEFAULT, "users/ada/orders/a/lines/b"), none);
    }

    /// That FireCraft changed the document `id` of the first target.
    fn landed(rig: &Rig, id: &str, now: Now) -> Landed {
        Landed {
            spot: order(rig, id),
            to: rig.front.firestore.leads[&rig.connection].clone(),
            this: rig.result().lines()[0].this().unwrap().clone(),
            path: DocumentPath::from_text(&format!("orders/{id}")).unwrap(),
            now,
        }
    }

    /// FireCraft changed a0012, which no target has yet, in a way whose outcome must be read, and
    /// no tab but the result is open. Reading it is refused when it is not `answered`.
    fn changed_unheard(rig: &mut Rig, tab: TabId, result: TabId, answered: bool) {
        rig.act(Action::CloseTab(tab));
        rig.act(Action::ShowTab(result));
        assert!(rig.front.firestore.tabs.is_empty());
        rig.other_writes("orders/a0012", json!({"n": {"integerValue": "7777"}}));
        let landed = landed(rig, "a0012", Now::Read);
        if !answered {
            rig.refuse_after(0);
        }
        rig.forget();
        rig.front.firestore.land(landed);
        rig.settle();
        rig.wait();
        assert_eq!(rig.sent(), 1);
        rig.answer_all();
    }

    #[test]
    fn has_a_change_whose_outcome_had_to_be_read() {
        covers!("FS-205", "FS-011");
        for answered in [true, false] {
            let (mut rig, tab, result) = results(25);
            changed_unheard(&mut rig, tab, result, answered);
            rig.read(Reading::MoreOf(result, 0));
            rig.read(Reading::MoreOf(result, 1));
            assert_eq!(row_in(&rig, result, 0, "a0012").unwrap().1, whole(7_777));
            assert_eq!(rows_in(&rig, result, 1), untouched(20));
            // When it could not be read, its target alone is read as it is now.
            let lines = rig.front.firestore.several(result).unwrap().lines();
            let two: Vec<bool> = lines.iter().map(|it| it.two_times().is_some()).collect();
            assert_eq!(two, [!answered, false]);
        }
    }

    #[test]
    fn says_so_when_a_change_of_what_it_shows_could_not_be_read() {
        covers!("FS-205", "FS-012");
        let (mut rig, tab, result) = results(25);
        // What no target shows is told by the pages that bring it.
        changed_unheard(&mut rig, tab, result, false);
        let marked = |rig: &Rig| {
            let lines = rig.front.firestore.several(result).unwrap().lines();
            [0, 1].map(|at| {
                let halted = lines[at].halted.as_ref().map(|it| &it.report.message);
                let says = halted.is_some_and(|it| it.contains("could not be read again"));
                (lines[at].is_stale(), says)
            })
        };
        assert_eq!(marked(&rig), [(false, false); 2]);
        rig.other_writes("orders/a0002", json!({"n": {"integerValue": "7777"}}));
        rig.refuse_after(0);
        let news = landed(&rig, "a0002", Now::Read);
        rig.front.firestore.land(news);
        rig.settle();
        rig.wait();
        rig.answer_all();
        assert_eq!(marked(&rig), [(true, true), (false, false)]);
        assert_eq!(row_in(&rig, result, 0, "a0002").unwrap().1, whole(2));
        // Its next page does not make good what is shown, neither while it is read.
        rig.ask(Reading::MoreOf(result, 0));
        assert_eq!(marked(&rig), [(true, true), (false, false)]);
        rig.settle();
        assert_eq!(
            rig.front.firestore.several(result).unwrap().lines()[0].loaded(),
            20
        );
        assert_eq!(marked(&rig), [(true, true), (false, false)]);
        // Neither does one that is refused, whose reason is said first.
        rig.refuse_after(0);
        rig.read(Reading::MoreOf(result, 0));
        assert_eq!(marked(&rig)[0], (true, false));
        rig.answer_all();
        rig.read(Reading::MoreOf(result, 0));
        assert_eq!(marked(&rig), [(true, true), (false, false)]);
        // It is read by itself, and the others are not.
        rig.forget();
        rig.read(Reading::ReadTarget(result, 0));
        assert_eq!((rig.sent(), marked(&rig)), (3, [(false, false); 2]));
        assert_eq!(row_in(&rig, result, 0, "a0002").unwrap().1, whole(7_777));
        // A refresh that was on its way can have it from before too.
        rig.ask(Reading::Refresh(result));
        rig.spawner.run_until_stalled();
        let news = landed(&rig, "a0002", Now::Unread);
        rig.front.firestore.land(news);
        rig.settle();
        assert_eq!(marked(&rig), [(true, true), (false, false)]);
        rig.read(Reading::Refresh(result));
        assert_eq!(marked(&rig), [(false, false); 2]);
    }

    #[test]
    fn has_its_count_taken_at_its_own_time() {
        covers!("FS-011", "FS-010");
        let (mut rig, tab, result) = results(25);
        adds(&mut rig, tab, "a0014-new");
        rig.act(Action::ShowTab(result));
        let counted = |rig: &mut Rig| {
            rig.network.counted_at.lock().unwrap().clear();
            rig.read(Reading::CountShown(result));
            let lines = rig.front.firestore.several(result).unwrap().lines().iter();
            let counts = lines.map(|line| line.totals().counted().unwrap().to_owned());
            let counts: Vec<String> = counts.collect();
            let asked = rig.network.counted_at.lock().unwrap().clone();
            let of_now = asked.iter().filter(|at| at.is_none()).count();
            (counts, of_now)
        };
        let both = |first: &str| vec![first.to_owned(), String::from("25")];
        assert_eq!(counted(&mut rig), (both("25"), 0));
        loses(&mut rig, result, "orders/a0014-new");
        assert_eq!(counted(&mut rig), (both("26"), 1));
        rig.mood(Mood::Invalid);
        rig.read(Reading::CountShown(result));
        rig.mood(Mood::Answers);
        rig.network.counted_at.lock().unwrap().clear();
        rig.read(Reading::CalculateAgain(result));
        let asked = rig.network.counted_at.lock().unwrap().clone();
        assert_eq!(asked.iter().filter(|at| at.is_none()).count(), 1);
        assert_eq!(asked.len(), 2);
    }
}
