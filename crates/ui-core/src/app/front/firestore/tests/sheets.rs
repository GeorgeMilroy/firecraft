//! The tables of the panels: the columns, the order and the selection of each collection that is
//! loaded below the documents of a tab, and what is said of everything in one of them.

#[cfg(test)]
mod the_table_of_a_panel {
    use std::collections::BTreeSet;
    use std::sync::Arc;

    use firecraft_model::firestore::FieldPath;
    use firecraft_model::firestore::query::FieldOperator;
    use firecraft_testkit::covers;
    use serde_json::{Value as Json, json};

    use super::super::super::Reading;
    use super::super::super::collection::{Collection, DataView, Item, PanelItem, Sort, TableView};
    use super::super::super::columns::Arrange;
    use super::super::super::many::{Among, Doing, Wish};
    use super::super::super::query::form::Operator;
    use super::super::super::spot::Spot;
    use super::super::super::writing::{Answer, WriteDeed};
    use super::super::Rig;
    use crate::app::workspace::model::TabId;
    use crate::data_views::editors::Draft;
    use crate::data_views::layout::ColumnKey;

    const ORDERS: &str = "users/ada/orders";
    const REFUSED: &str = "1 document of this result cannot be read here";

    fn document(id: &str) -> Item {
        Item::Document(id.to_owned())
    }

    fn group(name: &str) -> Item {
        Item::Collection(name.to_owned())
    }

    fn key(path: &str) -> ColumnKey {
        ColumnKey::Field(FieldPath::parse(path).unwrap())
    }

    fn of(rig: &mut Rig, tab: TabId) -> &mut Collection {
        rig.front.firestore.collection_mut(tab).unwrap()
    }

    fn number(n: usize) -> Json {
        json!({"integerValue": n.to_string()})
    }

    /// `users/ada` and `users/bo` in panels, ada with twelve orders whose numbers fall, a page
    /// being ten, and bo with one; the orders of ada are open.
    fn orders() -> (Rig, TabId, Spot) {
        let mut rig = Rig::new();
        for name in ["ada", "bo"] {
            rig.put(&format!("users/{name}"), json!({"n": number(1)}));
        }
        for at in 0..12 {
            let fields = json!({"n": number(20 - at), "a": number(at % 3),
                "m": {"mapValue": {"fields": {"in": number(at)}}}});
            rig.put(&format!("{ORDERS}/o{at:02}"), fields);
        }
        rig.put(
            "users/bo/orders/b1",
            json!({"n": number(1), "a": number(1)}),
        );
        rig.set("behavior.firestore_page_size", 10);
        let tab = rig.open("users");
        of(&mut rig, tab).looks.view = DataView::Panels;
        goes(&mut rig, tab, &["ada", "orders"]);
        of(&mut rig, tab).focus_panel(2);
        rig.forget();
        let spot = rig.root().at(ORDERS);
        (rig, tab, spot)
    }

    /// Follows documents and collections by turns.
    fn goes(rig: &mut Rig, tab: TabId, names: &[&str]) {
        for (level, name) in names.iter().enumerate() {
            let item = if level % 2 == 0 {
                document(name)
            } else {
                group(name)
            };
            if rig.front.firestore.choose_in_panel(tab, level, Some(item)) {
                rig.read(Reading::Panel(tab, level + 1));
            }
        }
    }

    fn table<'a>(rig: &'a Rig, tab: TabId, spot: &Spot) -> TableView<'a> {
        let collection = rig.front.firestore.collection(tab).unwrap();
        collection.table_of(spot).expect("it has a table")
    }

    fn drawn(rig: &Rig, tab: TabId, spot: &Spot) -> String {
        let columns = table(rig, tab, spot).laid().shown_columns();
        let names = columns.iter().map(|it| it.name());
        names.collect::<Vec<_>>().join(" ")
    }

    /// The IDs in the order of the table.
    fn ids(rig: &Rig, tab: TabId, spot: &Spot) -> Vec<String> {
        let table = table(rig, tab, spot);
        let order = table.order();
        let ids = order.iter().map(|at| table.rows().get(at).unwrap());
        ids.map(|row| row.id.clone()).collect()
    }

    /// The IDs that the panel at `level` lists.
    fn listed(rig: &Rig, tab: TabId, level: usize) -> Vec<String> {
        let shown = rig.front.firestore.collection(tab).unwrap().shown_panels();
        let items = shown.panels[level].items.iter();
        items.map(|it: &PanelItem| it.item().name()).collect()
    }

    fn select(rig: &mut Rig, tab: TabId, spot: &Spot, rows: &[usize], all: bool) {
        let rows: BTreeSet<usize> = rows.iter().copied().collect();
        of(rig, tab).select_in(spot, Arc::new(rows), None, all);
    }

    fn selected(rig: &Rig, tab: TabId, spot: &Spot) -> Vec<String> {
        let table = table(rig, tab, spot);
        let (spots, _) = table.documents(Some(table.selected()));
        spots.iter().map(|it| it.id().to_owned()).collect()
    }

    #[test]
    fn has_the_columns_of_its_path_in_every_tab_and_panel_at_once() {
        covers!("FS-022");
        let (mut rig, tab, spot) = orders();
        assert_eq!(drawn(&rig, tab, &spot), "/ a m n");
        rig.read(Reading::OpenInNewTab(rig.root().at("users/bo/orders")));
        let bo = rig.front.workspace.focused_tab().unwrap().id();
        rig.forget();
        let place = Some(spot.clone());
        // What is changed in the panel shows in the tab of the same path, and the other way round.
        for _ in 0..2 {
            let step = Arrange::Step(key("n"), true);
            rig.read(Reading::Arrange(tab, place.clone(), step));
        }
        assert_eq!(drawn(&rig, tab, &spot), "/ n a m");
        assert_eq!(rig.drawn(bo), "/ n a");
        rig.arrange(bo, Arrange::Hide(key("a"), true));
        assert_eq!(drawn(&rig, tab, &spot), "/ n m");
        assert_eq!(rig.drawn(bo), "/ n");
        // The later change keeps the earlier one, whichever of the two made it.
        rig.read(Reading::Arrange(
            tab,
            place.clone(),
            Arrange::Width(key("n"), Some(90.0)),
        ));
        rig.read(Reading::Arrange(tab, place, Arrange::Split(key("m"), true)));
        assert_eq!(drawn(&rig, tab, &spot), "/ n m.in");
        assert_eq!(rig.drawn(bo), "/ n");
        assert_eq!(
            table(&rig, tab, &spot).laid().width_of(&key("n")),
            Some(90.0)
        );
        let own = of(&mut rig, bo).laid().width_of(&key("n"));
        assert_eq!(own, Some(90.0));
        // The table of the tab itself is of another path.
        assert_eq!(rig.drawn(tab), "/ n");
        assert_eq!(rig.sent(), 0);
        // It is there for the panel that is opened next, and at the next start.
        goes(&mut rig, tab, &["bo", "orders"]);
        let other = rig.root().at("users/bo/orders");
        assert_eq!(drawn(&rig, tab, &other), "/ n");
        let mut rig = rig.started_again();
        let again = rig.open(ORDERS);
        assert_eq!(rig.drawn(again), "/ n m.in");
    }

    #[test]
    fn grows_with_the_pages_and_follows_what_changes() {
        covers!("FS-022", "FS-205");
        let (mut rig, tab, spot) = orders();
        rig.put(&format!("{ORDERS}/o10"), json!({"late": number(1)}));
        assert_eq!(drawn(&rig, tab, &spot), "/ a m n");
        rig.read(Reading::Panel(tab, 2));
        assert_eq!(drawn(&rig, tab, &spot), "/ a m n late");
        assert_eq!(ids(&rig, tab, &spot).len(), 12);
        let gone = spot.below("o03");
        rig.write(WriteDeed::Delete(tab, vec![gone], Among::Picked, 0, None));
        rig.answer_sheet(Answer::Yes);
        let shown = table(&rig, tab, &spot);
        assert!(shown.missing().contains(&3) && shown.missing().len() == 1);
        assert_eq!(ids(&rig, tab, &spot).len(), 12, "it stays, marked");
        assert_eq!(shown.documents(None).0.len(), 11);
    }

    #[test]
    fn sorts_what_is_loaded_and_the_list_follows() {
        covers!("FS-053");
        let (mut rig, tab, spot) = orders();
        let collection = of(&mut rig, tab);
        assert!(!collection.is_whole_in(&spot), "more may exist");
        collection.sort_in(&spot, Sort::By(Some(("n", false))));
        let first = |rig: &Rig| ids(rig, tab, &spot)[..2].join(" ");
        assert_eq!(first(&rig), "o09 o08");
        assert_eq!(listed(&rig, tab, 2), ids(&rig, tab, &spot));
        // What comes stands where it belongs.
        assert_eq!(rig.sent(), 0);
        rig.read(Reading::Panel(tab, 2));
        assert_eq!(first(&rig), "o11 o10");
        assert!(of(&mut rig, tab).is_whole_in(&spot));
        of(&mut rig, tab).sort_in(&spot, Sort::By(Some(("a", true))));
        of(&mut rig, tab).sort_in(&spot, Sort::Too("n", Some(false)));
        assert_eq!(first(&rig), "o11 o08");
        let sort = table(&rig, tab, &spot).sort();
        assert_eq!(sort, [("a".into(), true), ("n".into(), false)]);
        // The table of the tab has an order of its own.
        assert!(of(&mut rig, tab).sort().is_empty());
        // It is there again when the documents are read anew, and in no other collection.
        rig.read(Reading::Refresh(tab));
        assert!(of(&mut rig, tab).table_of(&spot).is_none(), "they went");
        rig.read(Reading::Panel(tab, 1));
        rig.read(Reading::Panel(tab, 2));
        assert_eq!(table(&rig, tab, &spot).sort(), sort);
        assert_eq!(first(&rig), "o08 o05");
        goes(&mut rig, tab, &["bo", "orders"]);
        let other = rig.root().at("users/bo/orders");
        assert!(table(&rig, tab, &other).sort().is_empty());
        // A column that the layout does not bring any more orders nothing.
        goes(&mut rig, tab, &["ada", "orders"]);
        let place = Some(spot.clone());
        rig.read(Reading::Arrange(
            tab,
            place.clone(),
            Arrange::Split(key("m"), true),
        ));
        of(&mut rig, tab).sort_in(&spot, Sort::By(Some(("m.in", true))));
        assert_eq!(first(&rig), "o09 o08");
        rig.read(Reading::Arrange(
            tab,
            place,
            Arrange::Split(key("m"), false),
        ));
        assert_eq!(first(&rig), "o00 o01");
    }

    #[test]
    fn has_the_first_rows_in_the_order_and_the_filter_of_the_tab() {
        covers!("FS-053");
        let mut rig = Rig::new();
        for (id, n) in [("ada", 3), ("bo", 1), ("cy", 2)] {
            rig.put(&format!("users/{id}"), json!({"n": number(n)}));
        }
        let tab = rig.open("users");
        of(&mut rig, tab).looks.view = DataView::Panels;
        rig.forget();
        assert_eq!(listed(&rig, tab, 0), ["ada", "bo", "cy"]);
        of(&mut rig, tab).sort_loaded(Some(("n", false)));
        assert_eq!(listed(&rig, tab, 0), ["bo", "cy", "ada"]);
        rig.filters_by(tab, |filter| {
            filter.conditions_mut().change(|form| {
                let id = form.add_condition(form.root().id).unwrap();
                form.set_field(id, "n");
                form.set_operator(id, Operator::Compares(FieldOperator::GreaterThan));
                form.set_draft(id, Draft::Integer("1".into()));
            });
        });
        assert_eq!(listed(&rig, tab, 0), ["cy", "ada"]);
        let spot = of(&mut rig, tab).spot().clone();
        assert_eq!(ids(&rig, tab, &spot), listed(&rig, tab, 0));
        // The filter of the panel is one more, for as long as the panels are shown.
        of(&mut rig, tab).filter_panel(0, "ad");
        assert_eq!(listed(&rig, tab, 0), ["ada"]);
        assert_eq!(ids(&rig, tab, &spot), ["ada"]);
        of(&mut rig, tab).looks.view = DataView::Table;
        assert_eq!(ids(&rig, tab, &spot), ["cy", "ada"]);
        assert_eq!(rig.sent(), 0);
    }

    #[test]
    fn keeps_its_own_selection_which_its_filter_narrows() {
        covers!("FS-053");
        let (mut rig, tab, spot) = orders();
        let own = of(&mut rig, tab).spot().clone();
        select(&mut rig, tab, &own, &[1], false);
        select(&mut rig, tab, &spot, &[2, 0, 9], false);
        assert_eq!(selected(&rig, tab, &spot), ["o00", "o02", "o09"]);
        assert_eq!(selected(&rig, tab, &own), ["bo"]);
        // They are the same documents in another order, and more that come are not among them.
        of(&mut rig, tab).sort_in(&spot, Sort::By(Some(("n", false))));
        rig.read(Reading::Panel(tab, 2));
        assert_eq!(selected(&rig, tab, &spot), ["o09", "o02", "o00"]);
        // What the filter holds back is not selected any more, also when it is taken away.
        of(&mut rig, tab).filter_panel(2, "o0");
        assert_eq!(selected(&rig, tab, &spot).len(), 3);
        of(&mut rig, tab).filter_panel(2, "2");
        assert_eq!(selected(&rig, tab, &spot), ["o02"]);
        of(&mut rig, tab).filter_panel(2, "");
        assert_eq!(selected(&rig, tab, &spot), ["o02"]);
        assert_eq!(
            selected(&rig, tab, &own),
            ["bo"],
            "that is of another panel"
        );
        // It goes with its documents.
        rig.read(Reading::Refresh(tab));
        rig.read(Reading::Panel(tab, 1));
        rig.read(Reading::Panel(tab, 2));
        assert!(selected(&rig, tab, &spot).is_empty());
        assert!(selected(&rig, tab, &own).is_empty());
    }

    #[test]
    fn refuses_everything_while_documents_of_it_are_unread() {
        covers!("SEC-061");
        let (mut rig, tab, spot) = orders();
        let own = of(&mut rig, tab).spot().clone();
        let users = [own.below("ada"), own.below("bo")];
        let picked = [spot.below("o00"), spot.below("o01")];
        select(&mut rig, tab, &spot, &[0, 1], true);
        assert_eq!(
            of(&mut rig, tab).among_in(&spot, &picked),
            Among::AllSelected
        );
        assert!(of(&mut rig, tab).why_not_all().is_none());
        // The last page holds one that cannot be read.
        rig.put(&format!("{ORDERS}/o99"), json!({"x": {"laterValue": 1}}));
        rig.read(Reading::Panel(tab, 2));
        assert!(of(&mut rig, tab).why_not_all().is_some());
        assert!(of(&mut rig, tab).why_not_all_in(&spot).is_some());
        assert!(!of(&mut rig, tab).is_whole_in(&spot));
        assert!(rig.front.firestore.refuses_all(tab));
        // That is said of this panel, not of the others.
        of(&mut rig, tab).focus_panel(0);
        assert!(of(&mut rig, tab).why_not_all().is_none());
        assert!(!rig.front.firestore.refuses_all(tab));
        // It is what the documents are of that counts, whichever panel has the focus by now.
        rig.forget();
        let all = |spots: &[Spot], of: &Spot| {
            WriteDeed::Delete(tab, spots.to_vec(), Among::AllSelected, 0, Some(of.clone()))
        };
        rig.write(all(&picked, &spot));
        assert!(rig.sheet().is_none(), "nothing is asked");
        of(&mut rig, tab).focus_panel(2);
        rig.write(all(&users, &own));
        assert!(rig.sheet().is_some());
        rig.answer_sheet(Answer::No);
        // Those that were picked go on.
        rig.write(WriteDeed::Delete(
            tab,
            picked.to_vec(),
            Among::Picked,
            0,
            None,
        ));
        assert!(rig.sheet().is_some());
        rig.answer_sheet(Answer::Yes);
        assert_eq!(table(&rig, tab, &spot).missing().len(), 2);
    }

    #[test]
    fn judges_an_open_question_by_the_collection_that_it_is_of() {
        covers!("SEC-061");
        for refreshed in [false, true] {
            let (mut rig, tab, spot) = orders();
            rig.put(&format!("{ORDERS}/o99"), json!({"x": {"laterValue": 1}}));
            rig.put("users/bo/orders/b2", json!({"x": {"laterValue": 1}}));
            let wish = Wish {
                doing: Doing::Remove,
                among: Among::AllSelected,
                field: "n".into(),
                spots: vec![spot.below("o00"), spot.below("o01")],
                left_out: 0,
                of: Some(spot.clone()),
            };
            rig.write(WriteDeed::ChangeMany(tab, wish));
            // What cannot be read in another collection says nothing of this one.
            goes(&mut rig, tab, &["bo", "orders"]);
            of(&mut rig, tab).focus_panel(2);
            assert!(of(&mut rig, tab).why_not_all().is_some());
            rig.settle();
            assert!(rig.many().problem.is_none());
            // A page of this one does, while another is in use, and also when it is read again.
            goes(&mut rig, tab, &["ada", "orders"]);
            rig.read(Reading::Panel(tab, 2));
            of(&mut rig, tab).focus_panel(0);
            if refreshed {
                rig.read(Reading::Refresh(tab));
            }
            rig.presses();
            let problem = rig.many().problem.clone().unwrap();
            assert!(problem.message.starts_with(REFUSED), "{refreshed}");
            assert_eq!(rig.commits(), 0);
        }
    }

    /// The collection group `c` in panels, its first document opened down to the collection `c`
    /// in it, of which one document cannot be read, and the places of both.
    fn of_a_group() -> (Rig, TabId, [Spot; 2]) {
        let mut rig = Rig::new();
        for path in ["c/a0", "c/a0/c/a0b0", "c/a1", "c/a1/c/a1b0"] {
            rig.put(path, json!({"n": number(1)}));
        }
        rig.open("c");
        rig.read(Reading::OpenGroup(rig.root().at("c")));
        let tab = rig.front.workspace.focused_tab().unwrap().id();
        of(&mut rig, tab).looks.view = DataView::Panels;
        rig.put("c/a0/c/a0b1", json!({"x": {"laterValue": 1}}));
        goes(&mut rig, tab, &["c/a0", "c"]);
        let below = rig.root().at("c/a0/c");
        let group = of(&mut rig, tab).spot().clone();
        rig.forget();
        (rig, tab, [group, below])
    }

    #[test]
    fn of_a_group_and_of_a_collection_of_it_are_told_apart() {
        covers!("SEC-061");
        let (mut rig, tab, [group, below]) = of_a_group();
        let picked = [rig.root().at("c/a0/c/a0b0"), rig.root().at("c/a1/c/a1b0")];
        // The one that cannot be read is of the panel after it.
        assert!(of(&mut rig, tab).why_not_all_in(&group).is_none());
        assert!(of(&mut rig, tab).why_not_all_in(&below).is_some());
        let all = |spots: &[Spot], place: &Spot| {
            WriteDeed::Delete(
                tab,
                spots.to_vec(),
                Among::AllSelected,
                0,
                Some(place.clone()),
            )
        };
        rig.write(all(&picked[..1], &below));
        assert!(rig.sheet().is_none(), "nothing is asked");
        // Nor of one that the tab has no table of.
        rig.write(all(&picked[1..], &rig.root().at("c/a1/c")));
        assert!(rig.sheet().is_none(), "nothing is asked");
        rig.write(all(&picked, &group));
        assert!(rig.sheet().is_some());
        // Nor does another panel hide anything of the table that they were chosen in.
        let hide = Arrange::Hide(key("n"), true);
        rig.read(Reading::Arrange(tab, Some(below.clone()), hide));
        assert_eq!(drawn(&rig, tab, &below), "/");
        let note = rig.front.firestore.hidden_note(rig.question());
        assert_eq!(note, None);
        rig.answer_sheet(Answer::No);
        let one = vec![picked[0].clone()];
        rig.write(WriteDeed::Delete(tab, one, Among::Picked, 0, Some(below)));
        assert!(rig.front.firestore.hidden_note(rig.question()).is_some());
    }

    /// Also when the documents changed meanwhile, and the user is asked again about each version.
    #[test]
    fn says_in_every_question_what_the_table_hides_that_they_were_chosen_in() {
        covers!("SEC-052");
        for hidden_below in [false, true] {
            for chosen_below in [false, true] {
                let (mut rig, tab, [group, below]) = of_a_group();
                let hidden = if hidden_below { &below } else { &group };
                let hide = Arrange::Hide(key("n"), true);
                rig.read(Reading::Arrange(tab, Some(hidden.clone()), hide));
                let (path, chosen) = if chosen_below {
                    ("c/a0/c/a0b0", below)
                } else {
                    ("c/a1", group)
                };
                let spots = vec![rig.root().at(path)];
                let deed = WriteDeed::Delete(tab, spots, Among::Picked, 0, Some(chosen));
                rig.other_writes(path, json!({"n": number(2)}));
                rig.write(deed);
                let says = |rig: &Rig| {
                    let note = rig.front.firestore.hidden_note(rig.question());
                    assert_eq!(note.is_some(), hidden_below == chosen_below, "{path}");
                };
                says(&rig);
                for n in [3, 4] {
                    rig.answer_sheet(Answer::Yes);
                    rig.answer_sheet(Answer::Yes);
                    says(&rig);
                    rig.other_writes(path, json!({"n": number(n)}));
                }
                assert!(rig.held(path).is_some());
            }
        }
    }

    #[test]
    fn counts_what_a_group_could_not_read_for_the_group_alone() {
        covers!("SEC-061");
        let (mut rig, tab, [group, _]) = of_a_group();
        rig.put("c/a2", json!({"x": {"laterValue": 1}}));
        rig.read(Reading::Refresh(tab));
        goes(&mut rig, tab, &["c/a1", "c"]);
        let other = rig.root().at("c/a1/c");
        assert!(of(&mut rig, tab).why_not_all_in(&group).is_some());
        assert!(of(&mut rig, tab).why_not_all_in(&other).is_none());
    }

    #[test]
    fn selected_at_once_stands_for_everything_and_one_of_it_does_not() {
        covers!("SEC-061");
        let (mut rig, tab, spot) = orders();
        let one = [spot.below("o01")];
        select(&mut rig, tab, &spot, &[0, 1], true);
        assert_eq!(of(&mut rig, tab).among_in(&spot, &one), Among::Picked);
        // The only one there is stands for all.
        select(&mut rig, tab, &spot, &[1], true);
        assert_eq!(of(&mut rig, tab).among_in(&spot, &one), Among::AllSelected);
        select(&mut rig, tab, &spot, &[1], false);
        assert_eq!(of(&mut rig, tab).among_in(&spot, &one), Among::Picked);
    }

    #[test]
    fn has_no_document_selected_any_more_that_was_deleted() {
        covers!("FS-205");
        let (mut rig, tab, spot) = orders();
        select(&mut rig, tab, &spot, &[0, 1, 2], false);
        let gone = vec![spot.below("o00"), spot.below("o01")];
        let of_it = Some(spot.clone());
        rig.write(WriteDeed::Delete(tab, gone, Among::Picked, 0, of_it));
        rig.answer_sheet(Answer::Yes);
        assert_eq!(table(&rig, tab, &spot).missing().len(), 2);
        let selected: Vec<_> = table(&rig, tab, &spot).selected().iter().copied().collect();
        assert_eq!(selected, [2]);
        // Pointed at since, it is selected as it stands.
        select(&mut rig, tab, &spot, &[0, 2], false);
        let gone = vec![spot.below("o02")];
        rig.write(WriteDeed::Delete(
            tab,
            gone,
            Among::Picked,
            0,
            Some(spot.clone()),
        ));
        rig.answer_sheet(Answer::Yes);
        let selected: Vec<_> = table(&rig, tab, &spot).selected().iter().copied().collect();
        assert_eq!(selected, [0]);
    }

    /// What was selected under every parent in the tree of a panel stands for all that is loaded
    /// below what the panel is of, however the tab shows it by the time it is answered.
    #[test]
    fn judges_what_was_selected_across_parents_with_all_that_is_below() {
        covers!("SEC-061");
        let (mut rig, tab, spot) = orders();
        rig.put("users/bo/orders/b2", json!({"x": {"laterValue": 1}}));
        let own = of(&mut rig, tab).spot().clone();
        let (ada, bo) = (own.below("ada"), own.below("bo"));
        goes(&mut rig, tab, &["bo", "orders"]);
        let picked = vec![spot.below("o00"), spot.below("o01")];
        let all = |among: Among, of: &Spot| {
            WriteDeed::Delete(tab, picked.clone(), among, 0, Some(of.clone()))
        };
        // It is of what is below the users, and below bo, but not below ada.
        for (place, refused) in [(&own, true), (&bo, true), (&ada, false), (&spot, false)] {
            let why = |rig: &mut Rig, among| of(rig, tab).why_not_among(among, place).is_some();
            assert_eq!(why(&mut rig, Among::AllAcross), refused);
            assert!(!why(&mut rig, Among::Picked));
            assert!(!why(&mut rig, Among::AllSelected), "they are of one parent");
            rig.write(all(Among::AllAcross, place));
            assert_eq!(rig.sheet().is_none(), refused);
            if !refused {
                rig.answer_sheet(Answer::No);
            }
        }
        // It comes while the question is open, and the tab shows a table by then.
        rig.write(all(Among::AllAcross, &ada));
        assert!(rig.sheet().is_some());
        rig.put(&format!("{ORDERS}/o99"), json!({"x": {"laterValue": 1}}));
        goes(&mut rig, tab, &["ada", "orders"]);
        rig.read(Reading::Panel(tab, 2));
        of(&mut rig, tab).looks.view = DataView::Table;
        rig.answer_sheet(Answer::Yes);
        assert_eq!(rig.commits(), 0);
        // Of a place that the tab has nothing of it cannot be judged.
        rig.write(all(Among::AllAcross, &rig.root().at("users/nobody")));
        assert!(rig.sheet().is_none());
    }
}
