//! What is chosen in the panels of a tab, what is loaded and filtered in them, and what of it is
//! kept.

#[cfg(test)]
mod the_panels_of_a_tab {
    use firecraft_testkit::covers;
    use serde_json::json;

    use super::super::super::collection::{
        Collection, DataView, Item, PanelItem, PanelOf, TreeDeed,
    };
    use super::super::super::many::Among;
    use super::super::super::writing::{Answer, New, WriteDeed};
    use super::super::super::{Asker, Reading};
    use super::super::{Mood, Rig, tab_name};
    use crate::app::front::Action;
    use crate::app::workspace::model::TabId;
    use crate::data_views::tree_nodes::Tail;

    fn document(id: &str) -> Item {
        Item::Document(id.to_owned())
    }

    fn group(name: &str) -> Item {
        Item::Collection(name.to_owned())
    }

    fn field(name: &str) -> Item {
        Item::Field(name.to_owned())
    }

    fn panels(rig: &mut Rig, tab: TabId) -> &mut Collection {
        rig.front.firestore.collection_mut(tab).unwrap()
    }

    /// `users/ada` with the collections `notes` of one document and `orders` of `count`, and
    /// `users/bo` with none, shown in panels. A page is ten documents.
    fn ada(count: usize) -> (Rig, TabId) {
        let mut rig = Rig::new();
        let one = || json!({"n": {"integerValue": "1"}});
        rig.put(
            "users/ada",
            json!({"n": {"integerValue": "1"},
                "m": {"mapValue": {"fields": {"in": {"arrayValue": {"values":
                    [{"nullValue": null}, {"mapValue": {"fields":
                        {"deep": {"integerValue": "4"}}}}]}}}}}}),
        );
        rig.put("users/bo", one());
        rig.put("users/ada/notes/first", one());
        for at in 0..count {
            rig.put(&format!("users/ada/orders/o{at:02}"), one());
        }
        rig.set("behavior.firestore_page_size", 10);
        let tab = rig.open("users");
        panels(&mut rig, tab).looks.view = DataView::Panels;
        rig.forget();
        (rig, tab)
    }

    /// Chooses `items` from the first panel on, and asks for each panel that was not asked for.
    fn goes(rig: &mut Rig, tab: TabId, items: &[Item]) {
        for (level, item) in items.iter().enumerate() {
            if panels(rig, tab).choose_in_panel(level, Some(item.clone())) {
                rig.read(Reading::Panel(tab, level + 1));
            }
        }
    }

    /// The items of every panel, the chosen one with a star, those that are not there in
    /// brackets, and what ends them. A panel that was not asked for says so.
    fn shown(rig: &Rig, tab: TabId) -> Vec<String> {
        let shown = rig.front.firestore.collection(tab).unwrap().shown_panels();
        let panels = shown.panels.iter().map(|panel| {
            if matches!(panel.of, PanelOf::Absent) {
                return String::from("absent");
            }
            let items = panel.items.iter().map(|item| {
                let name = item.item().name();
                let star = if Some(item.item()) == panel.chosen {
                    "*"
                } else {
                    ""
                };
                match item {
                    PanelItem::Document { there: false, .. } => format!("({name}){star}"),
                    _ => format!("{name}{star}"),
                }
            });
            let mut said: Vec<String> = items.collect();
            if !panel.read {
                said.push("unasked".into());
            }
            said.extend(panel.ending.as_ref().map(|it| {
                String::from(match it {
                    Tail::More => "+more",
                    Tail::Loading => "+loading",
                    Tail::Failed(_) => "+failed",
                })
            }));
            said.join(" ")
        });
        panels.collect()
    }

    fn last(rig: &Rig, tab: TabId) -> String {
        shown(rig, tab).pop().unwrap()
    }

    fn deletes(rig: &mut Rig, tab: TabId, path: &str) {
        let spot = rig.root().at(path);
        rig.write(WriteDeed::Delete(tab, vec![spot], Among::Picked, 0));
        rig.answer_sheet(Answer::Yes);
    }

    fn makes(rig: &mut Rig, tab: TabId, collection: &str, id: &str) {
        let spot = rig.root().at(collection);
        rig.write(WriteDeed::CreateNew(tab, New::Document(spot)));
        let number = rig.sheet().unwrap().number();
        let making = rig.front.firestore.writing.making_mut(number).unwrap();
        making.set_id(id.to_owned());
        rig.answer_sheet(Answer::Yes);
        rig.agree();
    }

    #[test]
    fn follow_a_path_and_read_a_page_only_when_it_is_asked_for() {
        covers!("FS-005", "FS-140");
        let (mut rig, tab) = ada(12);
        let reads = |rig: &Rig| {
            let meter = &rig.front.firestore.meter;
            let figures = meter.of_tab(&tab_name(tab), &rig.root(), true);
            figures.exact.reads
        };
        let before = reads(&rig);
        assert_eq!(shown(&rig, tab), ["ada bo"]);
        // To choose reads nothing: it says that the next panel is still to be asked for.
        assert!(panels(&mut rig, tab).choose_in_panel(0, Some(document("ada"))));
        assert_eq!(shown(&rig, tab), ["ada* bo", "m n unasked"]);
        assert_eq!(rig.sent(), 0);
        let seen = panels(&mut rig, tab).panels_seen();
        assert_eq!(seen, panels(&mut rig, tab).panels_seen());
        rig.read(Reading::Panel(tab, 1));
        assert_ne!(seen, panels(&mut rig, tab).panels_seen());
        assert_eq!(rig.sent(), 1);
        assert_eq!(last(&rig, tab), "notes orders m n");
        goes(&mut rig, tab, &[document("ada"), group("orders")]);
        assert_eq!(rig.sent(), 2);
        assert!(last(&rig, tab).ends_with("o09 +more"));
        assert_eq!(reads(&rig), before + 1 + 10);
        rig.read(Reading::Panel(tab, 2));
        assert!(last(&rig, tab).ends_with("o10 o11"));
        assert_eq!((rig.sent(), reads(&rig)), (3, before + 1 + 12));
        // What is whole is not asked for once more, nor a panel that is not there.
        for level in [0, 1, 2, 3, usize::MAX] {
            rig.read(Reading::Panel(tab, level));
        }
        assert_eq!(rig.sent(), 3);

        // Another item ends the path after it, and what was loaded is still there.
        goes(&mut rig, tab, &[document("bo")]);
        assert_eq!(shown(&rig, tab), ["ada bo*", "n"]);
        assert_eq!(rig.sent(), 4);
        goes(&mut rig, tab, &[document("ada"), group("orders")]);
        assert!(last(&rig, tab).ends_with("o10 o11"));
        assert_eq!(rig.sent(), 4);
        // The same once more leaves what is after it, and nothing chosen leaves only this panel.
        assert!(!panels(&mut rig, tab).choose_in_panel(0, Some(document("ada"))));
        assert_eq!(shown(&rig, tab).len(), 3);
        assert_eq!(panels(&mut rig, tab).shown_panels().focused, 0);
        assert!(!panels(&mut rig, tab).choose_in_panel(0, None));
        assert_eq!(shown(&rig, tab), ["ada bo"]);
        // What is not in a panel cannot be chosen there.
        for item in [document("eve"), group("orders"), field("n")] {
            assert!(!panels(&mut rig, tab).choose_in_panel(0, Some(item)));
        }
        assert!(!panels(&mut rig, tab).choose_in_panel(4, Some(document("ada"))));
        assert_eq!(shown(&rig, tab), ["ada bo"]);
    }

    #[test]
    fn say_what_was_refused_or_stopped_and_ask_again_only_for_that() {
        covers!("FS-005", "FS-140");
        let (mut rig, tab) = ada(12);
        for at in 0..10 {
            rig.put(&format!("users/z{at}"), json!({}));
        }
        rig.read(Reading::Refresh(tab));
        rig.forget();
        rig.mood(Mood::Refuses);
        goes(&mut rig, tab, &[document("ada")]);
        rig.read(Reading::Panel(tab, 0));
        let both = shown(&rig, tab);
        assert!(both[0].ends_with("z7 +failed"), "{both:?}");
        assert_eq!(both[1], "m n unasked +failed");
        assert_eq!(rig.sent(), 2);
        // One that failed is not asked for by choosing its document once more.
        assert!(!panels(&mut rig, tab).choose_in_panel(0, Some(document("ada"))));
        rig.answer_all();
        rig.mood(Mood::Answers);
        rig.read(Reading::Panel(tab, 1));
        assert_eq!(last(&rig, tab), "notes orders m n");
        assert!(shown(&rig, tab)[0].ends_with("+failed"));
        rig.read(Reading::Panel(tab, 0));
        assert!(shown(&rig, tab)[0].ends_with("z7 z8 z9"));

        // One that is on its way is stopped as the tree's are.
        goes(&mut rig, tab, &[document("ada"), group("orders")]);
        rig.ask(Reading::Panel(tab, 2));
        assert!(last(&rig, tab).ends_with("o09 +loading"));
        rig.read(Reading::Tree(tab, TreeDeed::Stop));
        let stopped = last(&rig, tab);
        assert!(stopped.contains("o09") && !stopped.contains("o10"));
        assert!(!stopped.ends_with("+loading"), "{stopped}");
        rig.read(Reading::Panel(tab, 2));
        assert!(last(&rig, tab).ends_with("o10 o11"));
    }

    #[test]
    fn ask_before_a_large_read() {
        covers!("PRD-015");
        let (mut rig, tab) = ada(40);
        rig.set("safety.large_read_items", 15);
        goes(&mut rig, tab, &[document("ada"), group("orders")]);
        rig.forget();
        for yes in [false, true] {
            rig.read(Reading::Panel(tab, 2));
            let question = rig.front.firestore.question(Some(tab)).unwrap();
            assert_eq!(question.spot.path(), Some("users/ada/orders"));
            assert!(matches!(question.asker, Asker::Tab(of) if of == tab));
            assert_eq!(rig.sent(), 0);
            assert!(last(&rig, tab).ends_with("o09 +loading"));
            if yes {
                rig.read(Reading::Answer(Asker::Tab(tab), true));
                assert!(last(&rig, tab).ends_with("o19 +more"));
            } else {
                rig.no(tab);
                assert_eq!(rig.sent(), 0);
                assert!(last(&rig, tab).ends_with("o09 +failed"));
            }
        }
        assert_eq!(rig.sent(), 1);
    }

    #[test]
    fn are_filtered_by_the_names_that_are_loaded_and_ask_nothing() {
        covers!("FS-053", "FS-205");
        let (mut rig, tab) = ada(12);
        goes(&mut rig, tab, &[document("ada"), group("orders")]);
        rig.forget();
        let counts = |rig: &Rig, level: usize| {
            let shown = rig.front.firestore.collection(tab).unwrap().shown_panels();
            (shown.panels[level].passing, shown.panels[level].loaded)
        };
        panels(&mut rig, tab).filter_panel(2, "O1");
        assert_eq!(
            (last(&rig, tab), counts(&rig, 2)),
            ("+more".into(), (0, 10))
        );
        assert_eq!(rig.sent(), 0);
        rig.read(Reading::Panel(tab, 2));
        assert_eq!(
            (last(&rig, tab), counts(&rig, 2)),
            ("o10 o11".into(), (2, 12))
        );
        // What was deleted is listed, and is not counted.
        deletes(&mut rig, tab, "users/ada/orders/o10");
        assert_eq!(last(&rig, tab), "(o10) o11");
        assert_eq!(counts(&rig, 2), (1, 11));
        // Collections and fields are found by their names, never by what they hold.
        rig.forget();
        panels(&mut rig, tab).filter_panel(1, "n");
        assert_eq!(shown(&rig, tab)[1], "notes n");
        // The chosen one leads on also where the filter leaves it out.
        assert_eq!(shown(&rig, tab).len(), 3);
        panels(&mut rig, tab).filter_panel(1, "1");
        assert_eq!(shown(&rig, tab)[1], "");
        panels(&mut rig, tab).filter_panel(9, "x");
        assert_eq!(shown(&rig, tab).len(), 3);
        // It goes with its panel, and the filter of another panel stays.
        panels(&mut rig, tab).choose_in_panel(1, Some(group("notes")));
        panels(&mut rig, tab).choose_in_panel(1, Some(group("orders")));
        assert_eq!(counts(&rig, 2), (11, 11));
        assert_eq!(shown(&rig, tab)[1], "");
        assert_eq!(rig.sent(), 0);
    }

    #[test]
    fn keep_what_is_chosen_when_rows_come_change_or_go() {
        covers!("FS-205", "FS-044");
        let (mut rig, tab) = ada(3);
        let path = [document("ada"), group("orders"), document("o01")];
        goes(&mut rig, tab, &path);
        assert_eq!(last(&rig, tab), "n");
        makes(&mut rig, tab, "users", "aa");
        assert_eq!(shown(&rig, tab)[0], "aa ada* bo");
        assert_eq!(shown(&rig, tab)[2], "o00 o01* o02");
        deletes(&mut rig, tab, "users/ada/orders/o01");
        assert_eq!(shown(&rig, tab)[2..], ["o00 (o01)* o02", "n"]);
        let of = panels(&mut rig, tab)
            .shown_panels()
            .panels
            .pop()
            .unwrap()
            .of;
        assert!(matches!(of, PanelOf::Document { there: false, .. }));

        // Read again, the path is as it was, and each panel waits until it is asked for.
        rig.forget();
        rig.read(Reading::Refresh(tab));
        assert_eq!(rig.sent(), 1);
        let after = ["aa ada* bo", "m n unasked", "unasked", "absent"];
        assert_eq!(shown(&rig, tab), after);
        rig.read(Reading::Panel(tab, 3));
        assert_eq!(rig.sent(), 1, "what is not there is not asked for");
        rig.read(Reading::Panel(tab, 1));
        rig.read(Reading::Panel(tab, 2));
        assert_eq!(shown(&rig, tab)[2..], ["o00 o02", "absent"]);

        // The page of the chosen document goes, and comes again.
        for at in 0..10 {
            rig.put(&format!("users/z{at}"), json!({}));
        }
        rig.read(Reading::Refresh(tab));
        rig.read(Reading::MoreInTab(tab));
        goes(&mut rig, tab, &[document("z9")]);
        assert_eq!(shown(&rig, tab).len(), 2);
        rig.read(Reading::PreviousInTab(tab));
        assert_eq!(last(&rig, tab), "absent");
        rig.read(Reading::MoreInTab(tab));
        assert_eq!(last(&rig, tab), "unasked");
    }

    #[test]
    fn of_a_collection_group_tell_a_row_from_the_same_document_further_down() {
        covers!("FS-005", "FS-140");
        let mut rig = Rig::new();
        let one = || json!({"n": {"integerValue": "1"}});
        for path in ["c/a", "c/a/c/b", "c/a/c/b/lines/l0"] {
            rig.put(path, one());
        }
        rig.read(Reading::OpenGroup(rig.root().at("c")));
        let tab = rig.front.firestore_tab().unwrap().0;
        rig.forget();
        goes(&mut rig, tab, &[document("c/a/c/b"), group("lines")]);
        assert_eq!(shown(&rig, tab), ["c/a c/a/c/b*", "lines* n", "l0"]);
        assert_eq!(rig.sent(), 2);
        goes(&mut rig, tab, &[document("c/a"), group("c"), document("b")]);
        assert_eq!(shown(&rig, tab)[2..], ["b*", "lines n"]);
        assert_eq!(rig.sent(), 4, "what is below it was there already");
    }

    #[test]
    fn stay_with_their_tab_and_lose_what_was_typed_on_another_connection() {
        covers!("UX-023", "UX-309");
        let (mut rig, tab) = ada(3);
        let there = rig.add_emulator("demo-other", "There");
        rig.settle();
        goes(&mut rig, tab, &[document("ada"), group("orders")]);
        panels(&mut rig, tab).filter_panel(0, "a");
        let state = |rig: &mut Rig, tab| {
            rig.read(Reading::Load(tab));
            let shown = panels(rig, tab).shown_panels();
            (shown.panels.len(), shown.panels[0].filter.clone())
        };
        let kept = (3, String::from("a"));
        rig.act(Action::DuplicateTab(tab));
        let copy = rig.focused();
        assert_eq!(state(&mut rig, copy), kept);
        rig.read(Reading::Open(rig.root().at("users/bo")));
        rig.read(Reading::Back(copy));
        assert_eq!(state(&mut rig, copy), kept);
        rig.forget();
        rig.act(Action::SetConnection(copy, there));
        assert_eq!(rig.sent(), 0);
        rig.put("users/ada", json!({}));
        assert_eq!(state(&mut rig, copy), (3, String::new()));
        assert_eq!(state(&mut rig, tab), kept);
    }

    #[test]
    fn count_what_cannot_be_read_in_them() {
        covers!("SEC-061");
        let (mut rig, tab) = ada(2);
        rig.put("users/ada/orders/odd", json!({"x": {"laterValue": 1}}));
        assert!(panels(&mut rig, tab).why_not_all().is_none());
        goes(&mut rig, tab, &[document("ada"), group("orders")]);
        assert_eq!(last(&rig, tab), "o00 o01");
        let shown = panels(&mut rig, tab).shown_panels();
        let unread: Vec<_> = shown.panels.iter().map(|panel| panel.unread).collect();
        assert_eq!(unread, [0, 0, 1]);
        assert!(panels(&mut rig, tab).why_not_all().is_some());
    }
}
