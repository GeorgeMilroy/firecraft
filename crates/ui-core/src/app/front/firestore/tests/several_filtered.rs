//! The local filter over the result of several targets (FS-053).

#[cfg(test)]
mod a_filter_of_a_result {
    use firecraft_model::firestore::query::FieldOperator;
    use firecraft_model::firestore::{Edition, Kind};
    use firecraft_testkit::covers;
    use serde_json::json;

    use super::super::super::Reading;
    use super::super::super::query::form::Operator;
    use super::super::super::query::local::LocalFilter;
    use super::super::{Action, Rig, TabId};
    use crate::data_views::editors::Draft;
    use crate::data_views::layout::ColumnKey;
    use crate::dates::SystemTime;

    const DEFAULT: &str = "(default)";
    const EQUAL: Operator = Operator::Compares(FieldOperator::Equal);
    const GREATER: Operator = Operator::Compares(FieldOperator::GreaterThan);

    /// The result of `orders` in two databases of one connection.
    fn both(first: usize, second: usize) -> (Rig, TabId) {
        let (mut rig, tab) = Rig::with_two_databases(first, second);
        let connection = rig.connection.clone();
        rig.knows_other(&connection);
        let result = rig.run_on(tab, &[DEFAULT, "other"]);
        rig.forget();
        (rig, result)
    }

    fn filter(rig: &mut Rig, tab: TabId, how: impl FnOnce(&mut LocalFilter)) {
        let (settings, system) = rig.front.display();
        let display = (settings, SystemTime::new(system.port()));
        let several = rig.front.firestore.several_mut(tab).unwrap();
        several
            .change_filter(how, display, Edition::Standard)
            .unwrap();
    }

    /// The IDs of the documents that pass, for each target.
    fn passing(rig: &Rig) -> Vec<Vec<String>> {
        let result = rig.result();
        let mut start = 0;
        let mut all = Vec::new();
        for line in result.lines() {
            let rows = result.rows();
            let id = |place: &usize| rows.get(start + place).unwrap().id.clone();
            all.push(line.passes().unwrap().iter().map(id).collect());
            start += line.rows();
        }
        all
    }

    #[test]
    fn lets_documents_of_every_target_through_and_judges_those_that_come() {
        covers!("FS-053");
        let (mut rig, result) = both(22, 3);
        assert!(rig.result().filtered().is_none());
        filter(&mut rig, result, |it| it.set_text("0001"));
        assert_eq!(passing(&rig), [["a0001"], ["b0001"]]);
        assert_eq!(rig.result().filtered().unwrap(), "2 of 13 loaded rows");
        filter(&mut rig, result, |it| it.set_text("0"));
        assert_eq!(rig.result().passed(), Some(13));
        filter(&mut rig, result, |it| it.set_text("001"));
        assert_eq!(rig.sent(), 0);
        // The documents of the first target come before those of the second.
        rig.read(Reading::MoreOf(result, 0));
        assert_eq!(passing(&rig)[0].len(), 11);
        assert_eq!(passing(&rig)[1], ["b0001"]);
        // It stands over what a refresh brings, and another change of it begins anew.
        rig.read(Reading::Refresh(result));
        assert_eq!(passing(&rig)[1], ["b0001"]);
        filter(&mut rig, result, LocalFilter::clear);
        assert!(rig.result().filtered().is_none());
        assert!(rig.result().lines()[0].passes().is_none());
    }

    #[test]
    fn has_conditions_of_which_one_on_the_id_is_met_in_every_collection() {
        covers!("FS-053");
        let (mut rig, result) = both(5, 3);
        rig.put("orders/b0002", json!({"n": {"integerValue": "2"}}));
        rig.read(Reading::Refresh(result));
        let field = rig.result().laid().columns()[1].key.clone();
        filter(&mut rig, result, |it| {
            it.add_condition(&field, Some(Kind::Integer))
        });
        // One that is not finished filters nothing.
        assert!(rig.result().filter().unwrap().is_unfinished());
        assert!(rig.result().filtered().is_none());
        let compare = |it: &mut LocalFilter, operator, draft: Draft| {
            it.conditions_mut().change(|form| {
                let id = form.conditions()[0].id;
                form.set_operator(id, operator);
                form.set_draft(id, draft);
            });
        };
        filter(&mut rig, result, |it| {
            compare(it, GREATER, Draft::Integer(String::from("1")));
        });
        assert_eq!(passing(&rig)[0], ["a0002", "a0003", "a0004", "b0002"]);
        filter(&mut rig, result, |it| {
            it.clear();
            it.add_condition(&ColumnKey::Id, None);
            compare(it, EQUAL, Draft::String(String::from("b0002")));
        });
        assert_eq!(passing(&rig), [["b0002"], ["b0002"]]);
    }

    #[test]
    fn goes_with_the_tab_and_not_into_the_session() {
        covers!("UX-023", "UX-024", "SEC-091");
        use firecraft_engine::commands::workspace_session::{Get, GetParams};
        let (mut rig, result) = both(5, 3);
        filter(&mut rig, result, |it| it.set_text("b000"));
        assert_eq!(rig.result().passed(), Some(3));
        rig.read(Reading::Clear(result));
        rig.read(Reading::Load(result));
        assert_eq!(rig.result().passed(), Some(3));
        rig.act(Action::DuplicateTab(result));
        let copy = rig.front();
        rig.read(Reading::Load(copy));
        assert_eq!(rig.result().passed(), Some(3));
        rig.settle();
        let saved = rig.call::<Get>(GetParams {}).session.unwrap();
        assert!(!serde_json::to_string(&saved).unwrap().contains("b000"));
        assert!(!format!("{:?}", rig.result()).contains("b000"));
    }

    #[test]
    fn follows_a_document_that_is_changed_elsewhere() {
        covers!("FS-053", "FS-205");
        let (mut rig, result) = both(5, 3);
        filter(&mut rig, result, |it| it.set_text("fresh"));
        assert_eq!(rig.result().passed(), Some(0));
        let tab = rig.open("orders/a0003");
        let spot = rig.root().at("orders/a0003");
        let edit = rig.edit(tab, &spot);
        rig.types(edit, "n", Draft::String(String::from("fresh")));
        rig.send(edit);
        rig.act(Action::ShowTab(result));
        assert_eq!(passing(&rig)[0], ["a0003"]);
        assert_eq!(rig.result().passed(), Some(1));
    }
}

#[cfg(test)]
mod totals_of_a_result {
    use firecraft_testkit::covers;

    use super::super::super::Reading;
    use super::super::Rig;
    use crate::app::front::firestore::query::totals::Total;

    fn counts(rig: &Rig) -> Vec<Option<String>> {
        let lines = rig.result().lines().iter();
        let shown = lines.map(|line| match line.totals().shown()?.results[0].1 {
            Total::Count(count) => Some(count.to_string()),
            _ => None,
        });
        shown.collect()
    }

    #[test]
    fn are_of_each_target_and_go_with_what_was_read() {
        covers!("FS-010", "FS-047");
        let (mut rig, tab) = Rig::with_two_databases(12, 3);
        let connection = rig.connection.clone();
        rig.knows_other(&connection);
        let result = rig.run_on(tab, &["(default)", "other"]);
        rig.forget();
        assert_eq!(rig.result().totals(), (false, false));
        // The query asks for none, and nothing is counted by itself.
        rig.read(Reading::Calculate(result));
        assert_eq!((rig.sent(), rig.result().has_totals()), (0, false));
        rig.read(Reading::CountShown(result));
        assert_eq!(rig.sent(), 2);
        let some = |count: &str| Some(count.to_owned());
        assert_eq!(counts(&rig), [some("12"), some("3")]);
        assert_eq!(rig.result().calculated(), 2);
        assert_eq!(rig.result().counted_by_server(), Some(15));
        // More of the rows of one changes neither.
        rig.read(Reading::MoreOf(result, 0));
        assert_eq!(counts(&rig), [some("12"), some("3")]);
        rig.read(Reading::HideTotals(result));
        assert_eq!(rig.result().totals(), (false, false));
        rig.read(Reading::CountShown(result));
        rig.read(Reading::Refresh(result));
        assert_eq!(counts(&rig), [None, None]);
    }

    #[test]
    fn are_said_to_be_there_once_none_is_waited_for() {
        covers!("FS-010");
        let (mut rig, tab) = Rig::with_two_databases(12, 3);
        let connection = rig.connection.clone();
        rig.knows_other(&connection);
        let result = rig.run_on(tab, &["(default)", "other"]);
        rig.refuse_after(1);
        rig.read(Reading::CountShown(result));
        assert_eq!(rig.result().calculated(), 1, "the other was refused");
        rig.answer_all();
        rig.ask(Reading::CalculateAgain(result));
        // One has its count and the other is asked: that is not announced as something new.
        assert!(rig.result().totals().0);
        assert_eq!(rig.result().calculated(), 0);
        rig.settle();
        assert_eq!(rig.result().calculated(), 2);
    }
}
