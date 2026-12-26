//! Go to path, and going to a document by its ID.

#[cfg(test)]
mod the_way_to_a_path {
    use firecraft_testkit::covers;

    use super::super::super::Reading;
    use super::super::super::spot::{Spot, SpotKind};
    use super::super::Rig;
    use crate::app::front::Action;
    use crate::app::front::going::Typed;

    impl Rig {
        fn typed(&mut self, text: &str) -> Typed {
            self.front.type_going(text);
            self.settle();
            self.front.going_to()
        }

        fn completed(&mut self, text: &str) -> Vec<String> {
            self.front.type_going(text);
            self.settle();
            let found = self.front.going_completions();
            found.into_iter().map(|one| one.text).collect()
        }

        fn refused(&mut self, text: &str) -> String {
            match self.typed(text) {
                Typed::Refused(why) => why,
                other => panic!("{text} is not refused: {other:?}"),
            }
        }

        /// Names of two databases, seen by listing them.
        fn with_names() -> Self {
            let mut rig = Self::new();
            for path in ["users/ada/orders/1", "users/ada", "staff/x", "stage/s"] {
                rig.put(path, serde_json::json!({}));
            }
            rig.put_in("stage", "plays/hamlet");
            rig.put_in("shop", "wares/1");
            let root = rig.root();
            for spot in [
                Spot::database(&rig.connection, "stage"),
                Spot::database(&rig.connection, "shop"),
                root.clone(),
            ] {
                rig.read(Reading::OpenTyped(spot));
            }
            rig.read(Reading::List(root.at("users/ada"), None));
            rig.forget();
            rig.front.open_going();
            rig
        }
    }

    #[test]
    fn names_seen_before_complete_the_segment_that_is_typed_without_a_request() {
        covers!("FS-007");
        let mut rig = Rig::with_names();
        assert_eq!(
            rig.completed(""),
            ["staff", "stage", "users", "(default)", "shop", "stage"]
        );
        assert_eq!(rig.completed("sta"), ["staff", "stage", "stage"]);
        // Only the segment that is typed is completed, and not what follows it.
        assert_eq!(rig.completed("u"), ["users"]);
        assert_eq!(rig.completed("users/"), ["users/ada"]);
        assert_eq!(rig.completed("users/ada/"), ["users/ada/orders"]);
        assert_eq!(rig.completed("shop/w"), ["shop/wares"]);
        assert_eq!(rig.completed("nothing"), [""; 0]);
        assert_eq!(rig.sent(), 0, "completing sends nothing");
        let shown = format!(
            "{:?} {:?}",
            rig.front.going(),
            rig.front.going_completions()
        );
        assert!(
            !shown.contains("nothing") && !shown.contains("wares"),
            "{shown}"
        );
    }

    #[test]
    fn a_path_is_read_in_the_database_shown_or_in_the_one_it_begins_with() {
        covers!("FS-007");
        let mut rig = Rig::with_names();
        let root = rig.root();
        let of = |path: &str| Typed::Opens(root.at(path));
        assert_eq!(rig.typed("users"), of("users"));
        assert_eq!(rig.typed("users/ada"), of("users/ada"));
        // As it was typed: a space is part of an ID.
        assert_eq!(rig.typed("users/ ada "), of("users/ ada "));
        let shop = Spot::database(&rig.connection, "shop");
        assert_eq!(rig.typed("shop/wares/1"), Typed::Opens(shop.at("wares/1")));
        assert_eq!(rig.typed("shop"), Typed::Opens(shop.clone()));
        assert_eq!(rig.typed("(default)/users"), of("users"));
        assert_eq!(rig.typed(""), Typed::Nothing);
        assert_eq!(rig.sent(), 0);
    }

    #[test]
    fn a_name_of_both_a_database_and_a_root_collection_is_read_both_ways() {
        covers!("FS-007");
        let mut rig = Rig::with_names();
        let here = rig.root();
        let there = Spot::database(&rig.connection, "stage");
        assert_eq!(
            rig.typed("stage/plays"),
            Typed::Either(vec![here.at("stage/plays"), there.at("plays")])
        );
        assert_eq!(
            rig.typed("stage"),
            Typed::Either(vec![here.at("stage"), there.clone()])
        );
        // While it is not known whether the collection was seen, nothing is opened.
        rig.front.open_going();
        rig.front.type_going("stage/plays");
        assert_eq!(rig.front.going_to(), Typed::Waits);
        // In that database itself it is no collection.
        rig.read(Reading::Open(there.clone()));
        rig.front.open_going();
        assert_eq!(rig.typed("stage/plays"), Typed::Opens(there.at("plays")));
    }

    #[test]
    fn a_whole_name_is_read_as_its_path_or_refused_without_a_request() {
        covers!("FS-007");
        let mut rig = Rig::with_names();
        let root = rig.root();
        let shop = Spot::database(&rig.connection, "shop");
        let own = "projects/demo-project/databases";
        for (typed, spot) in [
            ("(default)/documents/users/ada", root.at("users/ada")),
            ("(default)/documents/users", root.at("users")),
            ("(default)/documents", root.clone()),
            ("shop/documents/wares/1", shop.at("wares/1")),
        ] {
            assert_eq!(rig.typed(&format!("{own}/{typed}")), Typed::Opens(spot));
        }
        for (typed, why) in [
            (
                "projects/demo-other/databases/(default)/documents/users/ada",
                "This is a name in the project demo-other, and the connection is one of \
                 demo-project.",
            ),
            (
                &format!("{own}/cellar/documents/users/ada"),
                "This is a name in the database cellar, which is not known",
            ),
            (&format!("{own}/shop/documents/"), "Segment 6 is empty."),
            (&format!("{own}/shop/documents/wares/."), "Segment 7, “.”"),
        ] {
            let said = rig.refused(typed);
            assert!(said.starts_with(why), "{typed}: {said}");
            assert!(said.ends_with("navigation.path_invalid"), "{said}");
        }
        // What only begins like one is a path as any other.
        for path in ["projects", "projects/x", "projects/x/databases/y"] {
            assert_eq!(rig.typed(path), Typed::Opens(root.at(path)));
        }
        assert_eq!(rig.sent(), 0);
    }

    #[test]
    fn what_was_typed_is_in_no_debug_form() {
        covers!("SEC-091");
        let mut rig = Rig::with_names();
        for typed in ["users/__private__", "users/private", "stage/private", ""] {
            let read = rig.typed(typed);
            assert!(!format!("{read:?}").contains("private"), "{read:?}");
        }
        let said = rig.refused("users/__private__");
        assert!(said.contains("private"), "the user is told");
    }

    #[test]
    fn a_path_that_breaks_a_rule_names_the_segment_and_the_rule() {
        covers!("FS-007");
        let mut rig = Rig::with_names();
        for (path, segment) in [
            ("/users", "Segment 1 is empty."),
            ("users//x", "Segment 2 is empty."),
            ("users/ada/", "Segment 3 is empty."),
            ("users/..", "Segment 2, “..”"),
            ("__x__/a", "Segment 1, “__x__”"),
            // Counted as they were typed, the database first.
            ("shop/wares/.", "Segment 3, “.”"),
            // A slash at the end begins a segment, after a database as after any other.
            ("shop/", "Segment 2 is empty."),
            ("stage/", "Segment 2 is empty."),
        ] {
            let why = rig.refused(path);
            assert!(why.starts_with(segment), "{path}: {why}");
            assert!(why.contains("navigation.path_invalid"), "{why}");
        }
        let long = format!("users/{}", "x".repeat(1_501));
        assert!(rig.refused(&long).contains("1,500 bytes"));
        let name = "y".repeat(1_400);
        let heavy = [name.as_str(); 5].join("/");
        assert!(rig.refused(&heavy).contains("6 KiB"));
        let deep = ["c"; 201].join("/");
        assert!(rig.refused(&deep).contains("100 collections"));
        assert_eq!(rig.typed(&["c"; 200].join("/")), {
            Typed::Opens(rig.root().at(["c"; 200].join("/")))
        });
    }

    #[test]
    fn an_id_of_a_document_is_used_exactly_as_it_was_typed() {
        covers!("FS-007");
        let mut rig = Rig::with_names();
        let users = rig.root().at("users");
        rig.front.open_going_to_document(users.clone());
        for id in [" ada ", "a(b)", "ünï", "shop"] {
            assert_eq!(rig.typed(id), Typed::Opens(users.below(id)));
            assert!(rig.front.going_completions().is_empty());
        }
        for (id, rule) in [
            ("a/b", "slash"),
            (".", "two dots"),
            ("__id__", "two underscores"),
            (&"x".repeat(1_501), "1,500 bytes"),
        ] {
            let why = rig.refused(id);
            assert!(why.contains(rule), "{why}");
            assert!(why.contains("navigation.path_invalid"), "{why}");
        }
    }

    #[test]
    fn without_a_connection_in_front_one_is_chosen_first() {
        covers!("FS-007");
        let mut rig = Rig::with_names();
        rig.act(Action::GoHome);
        rig.front.open_going();
        assert!(rig.front.going().unwrap().within().is_none());
        assert_eq!(rig.typed("users"), Typed::Nothing);
        assert_eq!(rig.front.going_connections("her").len(), 1);
        assert_eq!(rig.front.going_connections("other").len(), 0);
        let id = rig.connection.clone();
        rig.front.choose_going_connection(&id);
        assert_eq!(rig.typed("users"), Typed::Opens(rig.root().at("users")));
        let opened = rig.front.going_completions();
        assert!(opened.iter().all(|one| one.kind != SpotKind::Document));
    }
}

#[cfg(test)]
mod an_address {
    use firecraft_testkit::covers;

    use super::super::Rig;
    use crate::app::front::Action;
    use crate::app::layout::LayoutClass;

    #[test]
    fn that_no_browser_can_be_started_for_is_said_not_to_be_opened() {
        covers!("SEC-032");
        let mut rig = Rig::with_alice().0;
        rig.front.opener = None;
        rig.front.perform(
            Action::OpenLink("https://example.com/a".to_owned()),
            LayoutClass::Wide,
        );
        let asked = rig.front.links.asked().unwrap().number;
        rig.front.open_link(asked);
        let said = rig.front.links.problem.take().unwrap().message;
        assert!(said.contains("was not opened") && !said.contains("example"));
        assert!(rig.front.links.asked().is_none());
    }
}
