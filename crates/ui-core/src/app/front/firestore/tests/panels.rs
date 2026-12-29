//! What is chosen in the panels of a tab, what is loaded and filtered in them, and what of it is
//! kept.

#[cfg(test)]
mod the_panels_of_a_tab {
    use std::sync::Arc;

    use firecraft_engine::commands::data_views::{List, ListOutput, ListParams};
    use firecraft_engine::commands::view_state::{Service, ViewState};
    use firecraft_engine::commands::workspace_session::{
        Get, GetParams, Panes, Save, SaveParams, SessionView, Tab,
    };
    use firecraft_model::firestore::query::FieldOperator;
    use firecraft_testkit::covers;
    use serde_json::json;

    use super::super::super::collection::{
        Collection, DataView, Detailed, Item, PanelItem, PanelOf, PanelView, TreeDeed,
    };
    use super::super::super::many::Among;
    use super::super::super::query::form::Operator;
    use super::super::super::spot::Spot;
    use super::super::super::views::ViewDeed;
    use super::super::super::writing::{Answer, New, WriteDeed};
    use super::super::super::{Asker, Reading};
    use super::super::{Mood, Rig, tab_name};
    use crate::app::front::Action;
    use crate::app::workspace::model::TabId;
    use crate::data_views::editors::Draft;
    use crate::data_views::tree_nodes::Tail;
    use crate::tokens::data::PANEL_PATH_BYTES;
    use crate::tokens::shell::{PANEL, PANEL_MAX, SIDE_MIN};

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
        rig.write(WriteDeed::Delete(tab, vec![spot], Among::Picked, 0, None));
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

    /// How wide the first `count` panels are, in points.
    fn widths(rig: &mut Rig, tab: TabId, count: usize) -> Vec<f32> {
        let path = panels(rig, tab).panel_path().clone();
        (0..count).map(|level| path.width(level)).collect()
    }

    fn saved(rig: &Rig) -> Vec<Tab> {
        match rig.call::<Get>(GetParams {}).session.unwrap().panes {
            Panes::Pane { tabs } => tabs,
            Panes::Split { .. } => panic!("there are two panes"),
        }
    }

    /// The session holds `views` of `users`, one in each tab, and the app is started again.
    fn begins_with(rig: &Rig, views: impl IntoIterator<Item = ViewState>) -> (Rig, Vec<TabId>) {
        let tabs = views.into_iter().map(|view| Tab {
            connection: rig.connection.clone(),
            database: Some(String::from("(default)")),
            service: Service::Firestore,
            tab_type: String::from("firestore.collection"),
            path: String::from("users"),
            page_size: None,
            query: None,
            view: Some(view),
            saved_view: None,
            title: None,
            pinned: false,
        });
        opens(rig, tabs.collect())
    }

    fn opens(rig: &Rig, tabs: Vec<Tab>) -> (Rig, Vec<TabId>) {
        let panes = Panes::Pane { tabs };
        let session = SessionView {
            panes,
            focused: None,
        };
        let _ = rig.call::<Save>(SaveParams { session });
        let again = rig.started_again();
        let tabs = again.front.workspace.tabs().into_iter();
        let tabs = tabs.map(|tab| tab.id()).collect();
        (again, tabs)
    }

    fn view_with(kind: &str, preview: String) -> ViewState {
        ViewState {
            view_kind: kind.to_owned(),
            columns: String::from("[]"),
            sort: String::from("[]"),
            filter: None,
            preview,
        }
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

        // Where not even the first page came, that is what is asked for once more.
        rig.mood(Mood::Refuses);
        rig.read(Reading::OpenInNewTab(rig.root().at("users/ada/notes")));
        let notes = rig.front.firestore_tab().unwrap().0;
        assert_eq!(shown(&rig, notes), ["unasked +failed"]);
        rig.mood(Mood::Answers);
        rig.read(Reading::Panel(notes, 0));
        assert_eq!(shown(&rig, notes), ["first"]);
    }

    #[test]
    fn ask_before_a_large_read() {
        covers!("PRD-015");
        let (mut rig, tab) = ada(40);
        rig.set("safety.large_read_items", 15);
        goes(&mut rig, tab, &[document("ada"), group("orders")]);
        rig.forget();
        // A stop takes the question back.
        rig.read(Reading::Panel(tab, 2));
        assert!(rig.front.firestore.question(Some(tab)).is_some());
        rig.read(Reading::Tree(tab, TreeDeed::Stop));
        assert!(rig.front.firestore.question(Some(tab)).is_none());
        assert!(last(&rig, tab).ends_with("o09 +more"));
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

        // So it is where the document was in the first panel.
        deletes(&mut rig, tab, "users/ada");
        let mut shown_now = panels(&mut rig, tab).shown_panels().panels;
        let of = shown_now.swap_remove(1).of;
        assert!(matches!(of, PanelOf::Document { there: false, .. }));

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
    fn come_back_where_they_were_and_read_nothing_by_themselves() {
        covers!("UX-024");
        let (mut rig, tab) = ada(3);
        let into = [document("ada"), field("m"), field("in"), Item::Index(1)];
        goes(&mut rig, tab, &into);
        let path = ["ada* bo", "notes orders m* n", "in*", "0 1*", "deep"];
        assert_eq!(shown(&rig, tab), path);
        assert_eq!(rig.sent(), 1, "values are there with their document");
        // What holds nothing has no panel of its own.
        goes(&mut rig, tab, &into[..3]);
        panels(&mut rig, tab).choose_in_panel(3, Some(Item::Index(0)));
        assert_eq!(shown(&rig, tab).len(), 4);
        goes(&mut rig, tab, &into);
        panels(&mut rig, tab).view_panel(1, PanelView::Json);
        panels(&mut rig, tab).view_panel(9, PanelView::Json);
        panels(&mut rig, tab).focus_panel(2);
        panels(&mut rig, tab).filter_panel(0, "typed");
        // One that is not there has no width, and one that got its usual width back has none.
        for (level, width) in [(0, 300.0), (1, 400.4), (4, 9_999.0), (5, 400.0), (0, 0.0)] {
            panels(&mut rig, tab).set_panel_width(level, Some(width));
        }
        panels(&mut rig, tab).set_panel_width(0, None);
        let wide = [PANEL, 400.0, PANEL, PANEL, PANEL_MAX, PANEL];
        assert_eq!(widths(&mut rig, tab, 6), wide);
        rig.settle();

        let mut again = rig.started_again();
        let session = serde_json::to_string(&saved(&again)).unwrap();
        assert!(session.contains("ada"));
        assert!(!session.contains("typed"), "{session}");
        let tab = again.front.firestore_tab().unwrap().0;
        assert_eq!(again.asked(), Vec::<String>::new());
        again.forget();
        again.read(Reading::Load(tab));
        assert_eq!(
            again.asked().len(),
            1,
            "the first page, and nothing below it"
        );
        let path = ["ada* bo", "m* n unasked", "in*", "0 1*", "deep"];
        assert_eq!(shown(&again, tab), path);
        let collection = panels(&mut again, tab);
        assert_eq!(collection.looks.view, DataView::Panels);
        assert_eq!(collection.shown_panels().focused, 2);
        let views = [0, 1, 2].map(|level| collection.panel_path().view(level));
        assert_eq!(views, [PanelView::List, PanelView::Json, PanelView::List]);
        assert_eq!(widths(&mut again, tab, 6), wide);
        // It is saved as it was.
        again.settle();
        assert_eq!(saved(&again), saved(&rig));

        // Also in a tab whose query is not in the history any more.
        let mut left = saved(&rig).into_iter();
        let mut gone = left.find(|tab| tab.path == "users").unwrap();
        gone.query = Some(99);
        let (mut again, tabs) = opens(&rig, vec![gone]);
        again.act(Action::ShowTab(tabs[0]));
        again.read(Reading::Load(tabs[0]));
        assert_eq!(shown(&again, tabs[0]), path);
    }

    #[test]
    fn open_from_a_session_that_knows_nothing_of_them_or_holds_damage() {
        covers!("UX-024", "SEC-091");
        let (rig, _) = ada(1);
        let with = |path: &str| json!({"cards": "table", "panels": path}).to_string();
        let known = r#"["document","ada"],["collection","orders"]"#;
        let long = "x".repeat(PANEL_PATH_BYTES);
        let paths = [
            // What a later version may add ends the path there.
            (
                format!(
                    r#"{{"path":[{known},["shelf","x"],["document","o00"]],"views":["json","board"],"focus":"9","widths":["1","x","65535","400"]}}"#
                ),
                2,
            ),
            (format!(r#"{{"path":[{known},7]}}"#), 2),
            (format!(r#"{{"path":[{known},["document"]]}}"#), 2),
            // Steps that do not follow each other, or are more than one.
            (String::from(r#"{"path":[["collection","orders"]]}"#), 0),
            (
                String::from(r#"{"path":[["document","ada"],["collection","a/b"]]}"#),
                1,
            ),
            (format!(r#"{{"path":[{known},["document","o00/x/y"]]}}"#), 2),
            (
                String::from(r#"{"path":[["document","ada"],["field","m"],["index","-1"]]}"#),
                2,
            ),
            (String::from(r#"{"widths":[400,"70000","-1",["400"]]}"#), 0),
            (String::from(r#"{"path":7,"widths":"400"}"#), 0),
            (String::new(), 0),
            (String::from("[7"), 0),
            ("[".repeat(9_000), 0),
            (format!(r#"{{"path":[{known}],"more":"{long}"}}"#), 0),
        ];
        let mut views = vec![
            view_with("table", String::new()),
            view_with("tree", String::from(r#"{"cards":"table"}"#)),
            view_with("board", with(&paths[0].0)),
        ];
        views.extend(
            paths
                .iter()
                .map(|(path, _)| view_with("panels", with(path))),
        );
        let (mut again, tabs) = begins_with(&rig, views.clone());
        assert_eq!(tabs.len(), views.len(), "a tab is lost");
        for tab in &tabs {
            again.act(Action::ShowTab(*tab));
            again.read(Reading::Load(*tab));
            assert_eq!(again.ids(*tab), ["ada", "bo"]);
        }
        let steps = |rig: &mut Rig, tab| {
            let path = panels(rig, tab).panel_path().clone();
            (0..).take_while(|at| path.chosen(*at).is_some()).count()
        };
        assert_eq!(steps(&mut again, tabs[0]), 0);
        assert_eq!(steps(&mut again, tabs[1]), 0);
        for (tab, (path, count)) in tabs[3..].iter().zip(&paths) {
            let short: String = path.chars().take(90).collect();
            assert_eq!(steps(&mut again, *tab), *count, "{short}");
            assert_eq!(panels(&mut again, *tab).looks.view, DataView::Panels);
        }
        let first = panels(&mut again, tabs[3]);
        let views_of = [0, 1].map(|level| first.panel_path().view(level));
        assert_eq!(views_of, [PanelView::Json, PanelView::List]);
        assert_eq!(first.shown_panels().focused, 2);
        // A width is one that a panel can have, of a panel that is there.
        let sound = [SIDE_MIN, PANEL, PANEL_MAX, PANEL];
        assert_eq!(widths(&mut again, tabs[3], 4), sound);
        for tab in &tabs[4..] {
            assert_eq!(widths(&mut again, *tab, 4), [PANEL; 4]);
        }
        // Nothing of it is saved as something else before the user changes it.
        again.act(Action::PinTab(tabs[0]));
        let kept: Vec<_> = saved(&again).into_iter().map(|tab| tab.view).collect();
        assert_eq!(
            kept[2..],
            views[2..].iter().cloned().map(Some).collect::<Vec<_>>()
        );
        // No name of the project is in what is written for debugging.
        let path = panels(&mut again, tabs[3]).panel_path().clone();
        let said = format!("{path:?} {:?}", document("ada"));
        assert!(!said.contains("ada") && !said.contains("orders"), "{said}");
    }

    #[test]
    fn are_kept_as_far_as_there_is_room_for_a_long_path() {
        covers!("UX-024");
        let (mut rig, _) = ada(0);
        let name = |at: usize| format!("{at:02}{}", "n".repeat(1_200));
        let deepest = json!({"mapValue": {"fields": {"end": {"nullValue": null}}}});
        let value = (1..18).rev().fold(
            deepest,
            |value, at| json!({"mapValue": {"fields": {name(at): value}}}),
        );
        rig.put("deep/one", json!({name(0): value}));
        let tab = rig.open("deep");
        panels(&mut rig, tab).looks.view = DataView::Panels;
        let mut into = vec![document("one")];
        into.extend((0..18).map(|at| field(&name(at))));
        goes(&mut rig, tab, &into);
        assert_eq!(last(&rig, tab), "end");
        rig.settle();
        let mut again = rig.started_again();
        let tab = again.front.firestore_tab().unwrap().0;
        again.read(Reading::Load(tab));
        let count = shown(&again, tab).len();
        assert!((10..=15).contains(&count), "{count}");
        let shown = panels(&mut again, tab).shown_panels();
        assert_eq!(shown.focused, count - 1);
        assert!(!matches!(shown.panels[count - 1].of, PanelOf::Absent));
    }

    #[test]
    fn end_at_the_first_that_is_not_loaded_and_keep_the_path() {
        covers!("FS-205");
        let (mut rig, tab) = ada(3);
        let path = [document("ada"), group("orders"), document("o01")];
        goes(&mut rig, tab, &path);
        let gone = |rig: &Rig| {
            let mut documents = rig.network.documents.lock().unwrap();
            documents.remove("(default)", "users/ada");
        };
        gone(&rig);
        rig.read(Reading::Refresh(tab));
        assert_eq!(shown(&rig, tab), ["bo", "absent"]);
        rig.put("users/ada", json!({"n": {"integerValue": "1"}}));
        rig.read(Reading::Refresh(tab));
        rig.read(Reading::Panel(tab, 1));
        rig.read(Reading::Panel(tab, 2));
        let whole = ["ada* bo", "notes orders* n", "o00 o01* o02", "n unasked"];
        assert_eq!(shown(&rig, tab), whole);
    }

    #[test]
    fn keep_what_was_typed_in_them_while_the_tab_shows_a_table() {
        covers!("UX-023");
        let (mut rig, tab) = ada(0);
        panels(&mut rig, tab).filter_panel(0, "bo");
        panels(&mut rig, tab).looks.view = DataView::Table;
        rig.read(Reading::Open(rig.root().at("users/bo")));
        rig.read(Reading::Back(tab));
        rig.read(Reading::Load(tab));
        assert_eq!(shown(&rig, tab), ["bo"]);
    }

    fn views_at(rig: &Rig, connection: &str) -> ListOutput {
        rig.call::<List>(ListParams {
            service: Service::Firestore,
            pattern: "users".into(),
            connection: Some(connection.into()),
            database: Some("(default)".into()),
        })
    }

    #[test]
    fn of_a_saved_view_name_no_document_on_another_connection() {
        covers!("UX-213");
        let (mut rig, tab) = ada(3);
        goes(&mut rig, tab, &[document("ada"), group("orders")]);
        panels(&mut rig, tab).filter_panel(0, "typed");
        panels(&mut rig, tab).set_panel_width(2, Some(400.0));
        rig.saves_view(tab, "Path", false);
        // One that shows no panels keeps no path.
        panels(&mut rig, tab).looks.view = DataView::Table;
        rig.saves_view(tab, "Rows", false);
        rig.does(ViewDeed::Leave(tab));
        panels(&mut rig, tab).set_panel_width(2, None);
        panels(&mut rig, tab).choose_in_panel(0, None);
        rig.forget();
        let apply = |rig: &mut Rig, tab, name: &str| {
            rig.does(ViewDeed::Apply(tab, name.to_owned()));
            let said = &mut rig.front.firestore.views.said;
            said.pop().map(|said| said.unwrap_or_default())
        };
        let _ = rig.front.firestore.views.said.drain(..);
        assert_eq!(apply(&mut rig, tab, "Path"), None);
        assert_eq!(rig.sent(), 0);
        assert_eq!(panels(&mut rig, tab).looks.view, DataView::Panels);
        assert_eq!(
            shown(&rig, tab),
            ["ada* bo", "notes orders* m n", "o00 o01 o02"]
        );
        assert_eq!(widths(&mut rig, tab, 3), [PANEL, PANEL, 400.0]);

        // Going from one view to another is seen, though neither was changed since.
        rig.does(ViewDeed::Leave(tab));
        panels(&mut rig, tab).looks.view = DataView::Panels;
        rig.saves_view(tab, "First", false);
        let _ = rig.front.firestore.views.said.drain(..);
        let mut seen = Vec::new();
        for name in ["First", "Path"] {
            assert_eq!(apply(&mut rig, tab, name), None);
            seen.push(panels(&mut rig, tab).panels_seen());
        }
        assert_ne!(seen[0], seen[1]);
        assert_eq!(shown(&rig, tab).len(), 3);

        let there = rig.add_emulator("demo-other", "There");
        rig.settle();
        let views = views_at(&rig, &there);
        let listed = serde_json::to_string(&views.views).unwrap();
        assert!(
            !listed.contains("ada") && !listed.contains("typed"),
            "{listed}"
        );
        let withheld = views.views.iter();
        let withheld = withheld.map(|view| (&*view.name, view.filter_values_withheld));
        assert_eq!(
            withheld.collect::<Vec<_>>(),
            [("First", false), ("Path", true), ("Rows", false)]
        );
        let users = Spot::database(&there, "(default)").at("users");
        rig.read(Reading::Open(users));
        let other = rig.front.firestore_tab().unwrap().0;
        let said = apply(&mut rig, other, "Path").unwrap();
        assert!(said.contains("from its first panel"), "{said}");
        assert_eq!(panels(&mut rig, other).looks.view, DataView::Panels);
        assert_eq!(shown(&rig, other).len(), 1);
        assert_eq!(widths(&mut rig, other, 3), [PANEL; 3]);
        assert_eq!(apply(&mut rig, other, "Rows"), None);

        // Beside the values of a local filter, both come back or neither does.
        rig.act(Action::ShowTab(tab));
        rig.filters_by(tab, |filter| {
            filter.conditions_mut().change(|form| {
                let id = form.add_condition(form.root().id).unwrap();
                form.set_field(id, "n");
                form.set_operator(id, Operator::Compares(FieldOperator::Equal));
                form.set_draft(id, Draft::Integer("1".into()));
            });
        });
        rig.saves_view(tab, "Both", false);
        rig.does(ViewDeed::Leave(tab));
        panels(&mut rig, tab).choose_in_panel(0, None);
        let _ = rig.front.firestore.views.said.drain(..);
        assert_eq!(apply(&mut rig, tab, "Both"), None);
        assert_eq!(shown(&rig, tab).len(), 3);
        assert!(!panels(&mut rig, tab).filter().is_unfinished());
        rig.act(Action::ShowTab(other));
        let said = apply(&mut rig, other, "Both").unwrap();
        assert!(
            said.contains("first panel and without the values"),
            "{said}"
        );
        assert_eq!(shown(&rig, other).len(), 1);
        assert!(panels(&mut rig, other).filter().is_unfinished());
    }

    #[test]
    fn stay_with_their_tab_and_lose_what_was_typed_on_another_connection() {
        covers!("UX-023", "UX-309");
        let (mut rig, tab) = ada(3);
        let there = rig.add_emulator("demo-other", "There");
        rig.settle();
        goes(&mut rig, tab, &[document("ada"), group("orders")]);
        panels(&mut rig, tab).filter_panel(0, "a");
        panels(&mut rig, tab).set_panel_width(1, Some(400.0));
        let state = |rig: &mut Rig, tab| {
            rig.read(Reading::Load(tab));
            let shown = panels(rig, tab).shown_panels();
            let filter = shown.panels[0].filter.clone();
            let count = shown.panels.len();
            (count, filter, widths(rig, tab, 2))
        };
        let wide = vec![PANEL, 400.0];
        let kept = (3, String::from("a"), wide.clone());
        rig.act(Action::DuplicateTab(tab));
        let copy = rig.focused();
        assert_eq!(state(&mut rig, copy), kept);
        // Each has its own from here on.
        panels(&mut rig, tab).set_panel_width(0, Some(300.0));
        assert_eq!(state(&mut rig, copy), kept);
        panels(&mut rig, tab).set_panel_width(0, None);
        rig.read(Reading::Open(rig.root().at("users/bo")));
        rig.read(Reading::Back(copy));
        assert_eq!(state(&mut rig, copy), kept);
        rig.forget();
        rig.act(Action::SetConnection(copy, there));
        assert_eq!(rig.sent(), 0);
        rig.put("users/ada", json!({}));
        assert_eq!(state(&mut rig, copy), (3, String::new(), wide));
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
        // It is said of the panel in use.
        panels(&mut rig, tab).focus_panel(2);
        assert!(panels(&mut rig, tab).why_not_all().is_some());
        panels(&mut rig, tab).focus_panel(0);
        assert!(panels(&mut rig, tab).why_not_all().is_none());
    }

    /// What the details beside the panels are of, and how it stands.
    fn detailed(rig: &mut Rig, tab: TabId) -> String {
        let collection = panels(rig, tab);
        collection.look_up_detailed();
        let path = |spot: &Spot| spot.path().unwrap().to_owned();
        match collection.detailed() {
            Detailed::Nothing => String::from("nothing"),
            Detailed::There { spot, partial, .. } => {
                assert!(!partial);
                path(spot)
            }
            Detailed::Missing { spot, gone: true } => format!("{} gone", path(spot)),
            Detailed::Missing { spot, gone: false } => format!("{} missing", path(spot)),
            Detailed::NotLoaded(spot) => format!("{} not loaded", path(spot)),
        }
    }

    /// The row `at` of the table of `path` is the selected one.
    fn points(rig: &mut Rig, tab: TabId, path: &str, at: usize) {
        let spot = rig.root().at(path);
        let rows = Arc::new([at].into());
        panels(rig, tab).select_in(&spot, rows, Some(at), false);
    }

    #[test]
    fn have_a_current_document_each_and_the_details_are_of_that_in_use() {
        covers!("FS-027");
        let (mut rig, tab) = ada(3);
        assert_eq!(detailed(&mut rig, tab), "nothing");
        let path = [document("ada"), group("orders")];
        goes(&mut rig, tab, &path);
        rig.forget();
        // A list has what is chosen in it, a panel of a document has that.
        assert_eq!(detailed(&mut rig, tab), "users/ada");
        panels(&mut rig, tab).focus_panel(0);
        assert_eq!(detailed(&mut rig, tab), "users/ada");
        panels(&mut rig, tab).focus_panel(2);
        assert_eq!(detailed(&mut rig, tab), "nothing");
        // A table has the row that is selected in it, whatever the next panel shows.
        panels(&mut rig, tab).view_panel(0, PanelView::Table);
        panels(&mut rig, tab).view_panel(2, PanelView::Table);
        points(&mut rig, tab, "users/ada/orders", 1);
        points(&mut rig, tab, "users", 1);
        assert_eq!(detailed(&mut rig, tab), "users/ada/orders/o01");
        let revision = panels(&mut rig, tab).detailed_revision();
        panels(&mut rig, tab).focus_panel(0);
        assert_eq!(detailed(&mut rig, tab), "users/bo");
        assert_ne!(panels(&mut rig, tab).detailed_revision(), revision);
        panels(&mut rig, tab).focus_panel(2);
        assert_eq!(detailed(&mut rig, tab), "users/ada/orders/o01");
        // The same again is nothing new to draw.
        let revision = panels(&mut rig, tab).detailed_revision();
        panels(&mut rig, tab).focus_panel(2);
        assert_eq!(detailed(&mut rig, tab), "users/ada/orders/o01");
        assert_eq!(panels(&mut rig, tab).detailed_revision(), revision);
        // A tree goes on to the documents below, for which a table has no row.
        let deeper = rig.root().at("users/ada/orders/o02");
        panels(&mut rig, tab).view_panel(0, PanelView::Tree);
        panels(&mut rig, tab).point_in_panel(0, Some(deeper));
        panels(&mut rig, tab).focus_panel(0);
        assert_eq!(detailed(&mut rig, tab), "users/ada/orders/o02");
        panels(&mut rig, tab).view_panel(0, PanelView::Table);
        assert_eq!(detailed(&mut rig, tab), "nothing");
        assert_eq!(rig.sent(), 0);
    }

    #[test]
    fn say_of_a_current_document_that_it_went_and_never_show_another() {
        covers!("FS-027");
        let (mut rig, tab) = ada(12);
        goes(&mut rig, tab, &[document("ada"), group("orders")]);
        panels(&mut rig, tab).view_panel(2, PanelView::Table);
        panels(&mut rig, tab).focus_panel(2);
        points(&mut rig, tab, "users/ada/orders", 1);
        // What the filter of the panel holds back is not what is current there.
        panels(&mut rig, tab).filter_panel(2, "o00");
        assert_eq!(detailed(&mut rig, tab), "nothing");
        panels(&mut rig, tab).filter_panel(2, "");
        points(&mut rig, tab, "users/ada/orders", 1);
        assert_eq!(detailed(&mut rig, tab), "users/ada/orders/o01");
        deletes(&mut rig, tab, "users/ada/orders/o01");
        assert_eq!(detailed(&mut rig, tab), "users/ada/orders/o01 gone");
        // Of the first panel too.
        panels(&mut rig, tab).view_panel(0, PanelView::Table);
        panels(&mut rig, tab).focus_panel(0);
        points(&mut rig, tab, "users", 1);
        assert_eq!(detailed(&mut rig, tab), "users/bo");
        deletes(&mut rig, tab, "users/bo");
        assert_eq!(detailed(&mut rig, tab), "users/bo gone");
        // A tree keeps what is marked in it, and a filter can hold that back all the same.
        panels(&mut rig, tab).view_panel(2, PanelView::Tree);
        panels(&mut rig, tab).focus_panel(2);
        let marked = rig.root().at("users/ada/orders/o02");
        panels(&mut rig, tab).point_in_panel(2, Some(marked));
        for (filter, of) in [("o00", "nothing"), ("", "users/ada/orders/o02")] {
            panels(&mut rig, tab).filter_panel(2, filter);
            assert_eq!(detailed(&mut rig, tab), of);
        }
        panels(&mut rig, tab).focus_panel(0);
        // What was never loaded is not asked for.
        rig.forget();
        let other = rig.root().at("users/eve");
        panels(&mut rig, tab).point_in_panel(0, Some(other));
        assert_eq!(detailed(&mut rig, tab), "users/eve not loaded");
        assert_eq!(rig.sent(), 0);
        // Rows that are read again begin without a current one, and what was chosen is still so.
        points(&mut rig, tab, "users", 0);
        rig.read(Reading::Refresh(tab));
        assert_eq!(detailed(&mut rig, tab), "nothing");
        panels(&mut rig, tab).view_panel(0, PanelView::List);
        assert_eq!(detailed(&mut rig, tab), "users/ada");
    }

    #[test]
    fn have_no_current_document_of_another_connection_or_of_another_tab() {
        covers!("FS-027", "UX-309");
        let (mut rig, tab) = ada(3);
        let there = rig.add_emulator("demo-other", "There");
        rig.settle();
        panels(&mut rig, tab).view_panel(0, PanelView::Table);
        points(&mut rig, tab, "users", 1);
        assert_eq!(detailed(&mut rig, tab), "users/bo");
        rig.act(Action::DuplicateTab(tab));
        let copy = rig.focused();
        rig.read(Reading::Load(copy));
        points(&mut rig, copy, "users", 0);
        assert_eq!(detailed(&mut rig, copy), "users/ada");
        assert_eq!(detailed(&mut rig, tab), "users/bo");
        // The same path is another document there.
        rig.act(Action::SetConnection(copy, there));
        rig.put("users/ada", json!({"x": {"nullValue": null}}));
        rig.read(Reading::Load(copy));
        assert!(!panels(&mut rig, copy).rows().is_empty());
        assert_eq!(detailed(&mut rig, copy), "nothing");
        assert_eq!(detailed(&mut rig, tab), "users/bo");
    }

    #[test]
    fn lead_to_a_document_only_where_one_of_them_shows_it() {
        covers!("UX-365");
        let (mut rig, tab) = ada(3);
        goes(&mut rig, tab, &[document("ada"), group("orders")]);
        rig.forget();
        let shows = |rig: &mut Rig, path: &str| {
            let spot = rig.root().at(path);
            let led = panels(rig, tab).show_in_panels(&spot);
            let focused = panels(rig, tab).focused_panel();
            (led, focused, detailed(rig, tab))
        };
        // In a list another row is not chosen for it, which would end the path.
        assert_eq!(shows(&mut rig, "users/bo").0, None);
        assert_eq!(shown(&rig, tab).len(), 3);
        let of = String::from("users/ada");
        panels(&mut rig, tab).view_panel(2, PanelView::Table);
        panels(&mut rig, tab).focus_panel(2);
        assert_eq!(shows(&mut rig, "users/ada"), (Some((1, None)), 1, of));
        let of = String::from("users/ada/orders/o02");
        let there = (Some((2, Some(2))), 2, of);
        assert_eq!(shows(&mut rig, "users/ada/orders/o02"), there);
        let spot = rig.root().at("users/ada/orders");
        let table = panels(&mut rig, tab).table_of(&spot).unwrap();
        assert_eq!(*table.selected().as_ref(), [2].into());
        // Nor is a filter taken away for it.
        panels(&mut rig, tab).filter_panel(2, "o00");
        assert_eq!(shows(&mut rig, "users/ada/orders/o02").0, None);
        assert_eq!(rig.sent(), 0);
    }
}
