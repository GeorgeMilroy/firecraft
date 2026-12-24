//! A query saved to a file and opened from one: nothing of the user's is replaced by a file that
//! cannot be read whole, and nothing of a file is said where it could be kept.

#[cfg(test)]
mod query_files {
    use std::sync::Arc;

    use firecraft_engine::commands::query_files::Existing;
    use firecraft_engine::commands::saved_queries::ScopeView;
    use firecraft_model::error_code;
    use firecraft_model::firestore::query::{FieldOperator, MAX_QUERY_BYTES};
    use firecraft_model::{Category, Error};
    use firecraft_ports::fakes::{FakeFilePicker, FakeFileSink, FakeFileSource, SinkContents};
    use firecraft_testkit::covers;
    use serde_json::json;

    use super::super::{Action, Reading, Rig, SECRET};
    use crate::app::front::firestore::filing::queries::Importing;
    use crate::app::front::firestore::library::LibraryDeed;
    use crate::app::front::firestore::query::form::Operator;
    use crate::app::workspace::model::TabId;
    use crate::data_views::editors::Draft;

    const EQUAL: Operator = Operator::Compares(FieldOperator::Equal);

    /// Orders with a condition written on them, and a picker that the test answers for.
    fn written() -> (Rig, TabId, FakeFilePicker) {
        let mut rig = Rig::with_orders();
        let picker = FakeFilePicker::new();
        rig.front.files = Some(Arc::new(picker.clone()));
        let tab = rig.open("orders");
        rig.only(tab, "status", EQUAL, Draft::String("paid".to_owned()));
        rig.forget();
        (rig, tab, picker)
    }

    fn save(rig: &mut Rig, picker: &FakeFilePicker, tab: TabId) -> SinkContents {
        let (sink, contents) = FakeFileSink::new();
        picker.choose_save(Some(sink));
        rig.read(Reading::SaveFile(tab));
        contents
    }

    fn open(rig: &mut Rig, picker: &FakeFilePicker, bytes: impl Into<Vec<u8>>) {
        picker.choose_files(vec![FakeFileSource::new("mine.json", bytes.into())]);
        rig.read(Reading::OpenFile);
    }

    fn front(rig: &Rig) -> TabId {
        rig.front.firestore_tab().unwrap().0
    }

    fn status(rig: &mut Rig, tab: TabId) -> Vec<(String, Option<Draft>)> {
        let form = rig.collection(tab).builder.form();
        let conditions = form.conditions().into_iter();
        conditions
            .map(|it| (it.field.clone(), it.compared.draft().cloned()))
            .collect()
    }

    fn said(rig: &Rig) -> String {
        let problem = rig.front.firestore.library.problem.as_ref();
        problem.map(|it| it.message.clone()).unwrap_or_default()
    }

    fn nested(levels: usize) -> String {
        format!(
            r#"{{"firecraft":"query","formatVersion":1,"x":{}{}}}"#,
            "[".repeat(levels),
            "]".repeat(levels)
        )
    }

    #[test]
    fn a_query_goes_to_a_file_and_comes_back_and_nothing_is_sent() {
        covers!("FS-214");
        let (mut rig, tab, picker) = written();
        let file = save(&mut rig, &picker, tab).get().unwrap();
        assert_eq!(picker.save_requests(), ["query-orders.json"]);
        assert!(rig.front.firestore.library.done.is_some());
        let read: serde_json::Value = serde_json::from_slice(&file).unwrap();
        assert_eq!(read["firecraft"], json!("query"));
        assert_eq!(read["formatVersion"], json!(1));

        // Where nothing would be lost it is opened in the tab in front, and it is not run.
        rig.collection(tab).builder.clear();
        open(&mut rig, &picker, file);
        assert_eq!((front(&rig), rig.sent()), (tab, 0));
        let paid = Draft::String("paid".to_owned());
        assert_eq!(status(&mut rig, tab), [("status".to_owned(), Some(paid))]);
        assert!(rig.front.firestore.filing.was_opened());
        assert!(!rig.front.firestore.filing.was_opened(), "told once");
        let (filters, several) = picker.open_requests().remove(0);
        assert_eq!(
            (filters[0].extensions.clone(), several),
            (vec!["json"], false)
        );
    }

    #[test]
    fn what_was_written_and_not_run_is_kept_and_the_file_opens_beside_it() {
        covers!("FS-214", "UX-365");
        let (mut rig, tab, picker) = written();
        let file = save(&mut rig, &picker, tab).get().unwrap();
        rig.collection(tab).builder.clear();
        rig.only(tab, "status", EQUAL, Draft::String("mine".to_owned()));
        open(&mut rig, &picker, file);
        let other = front(&rig);
        assert_ne!(other, tab);
        let draft = |text: &str| Some(Draft::String(text.to_owned()));
        assert_eq!(status(&mut rig, tab)[0].1, draft("mine"));
        assert_eq!(status(&mut rig, other)[0].1, draft("paid"));
    }

    #[test]
    fn a_file_that_cannot_be_read_whole_changes_nothing_and_says_why() {
        covers!("FS-214", "SEC-061");
        let (mut rig, tab, picker) = written();
        let good = save(&mut rig, &picker, tab).get().unwrap();
        let good = String::from_utf8(good).unwrap();
        let larger = |by: usize| {
            let mut text = good.clone();
            text.push_str(&" ".repeat(MAX_QUERY_BYTES + by - good.len()));
            text.into_bytes()
        };
        let newer = good.replace("\"formatVersion\": 1", "\"formatVersion\": 99");
        let added = good.replacen('{', "{\"notOurs\": true,", 1);
        assert!(newer != good && added != good);
        let before = status(&mut rig, tab);
        let bad: [Vec<u8>; 9] = [
            Vec::new(),
            b"select everything".to_vec(),
            vec![0xff, 0xfe, 0x00],
            larger(1),
            nested(200).into_bytes(),
            nested(100_000).into_bytes(),
            newer.into_bytes(),
            added.into_bytes(),
            b"{\"firecraft\": \"settings\", \"formatVersion\": 1}".to_vec(),
        ];
        for (at, bytes) in bad.into_iter().enumerate() {
            rig.front.firestore.library.problem = None;
            rig.collection(tab).builder.clear();
            let empty = status(&mut rig, tab);
            open(&mut rig, &picker, bytes);
            assert!(
                said(&rig).contains("nothing was changed"),
                "{at}: {}",
                said(&rig)
            );
            assert!(said(&rig).contains("mine.json"));
            assert!(said(&rig).len() < 2_000, "{at}");
            assert_eq!((front(&rig), status(&mut rig, tab)), (tab, empty), "{at}");
            assert!(!rig.front.firestore.filing.was_opened());
        }
        assert_eq!(rig.sent(), 0);
        // One of exactly the size that is allowed is read.
        rig.front.firestore.library.problem = None;
        open(&mut rig, &picker, larger(0));
        assert_eq!((said(&rig), status(&mut rig, tab)), (String::new(), before));
    }

    #[test]
    fn a_cancel_says_nothing_and_a_failure_says_so_and_can_be_tried_again() {
        covers!("FS-214");
        let (mut rig, tab, picker) = written();
        // With nothing chosen the picker answers as after a cancel.
        rig.read(Reading::SaveFile(tab));
        rig.read(Reading::OpenFile);
        assert_eq!(said(&rig), "");
        assert!(rig.front.firestore.library.done.is_none());

        let full = || Error::new(Category::Internal, error_code!("storage.full"));
        let (sink, contents) = FakeFileSink::new();
        sink.faults().fail_next(FakeFileSink::FINISH, full());
        picker.choose_save(Some(sink));
        rig.read(Reading::SaveFile(tab));
        assert_ne!(said(&rig), "");
        assert!(rig.front.firestore.library.done.is_none() && contents.get().is_none());
        rig.front.firestore.library.problem = None;
        assert!(save(&mut rig, &picker, tab).get().is_some());

        let file = FakeFileSource::new("mine.json", b"{}".to_vec());
        file.faults().fail_next(FakeFileSource::READ, full());
        picker.choose_files(vec![file]);
        rig.read(Reading::OpenFile);
        assert_ne!(said(&rig), "");
        assert_eq!(status(&mut rig, tab).len(), 1);
    }

    #[test]
    fn with_no_collection_in_front_the_file_opens_in_a_tab_of_its_own() {
        covers!("FS-214");
        let (mut rig, tab, picker) = written();
        let file = save(&mut rig, &picker, tab).get().unwrap();
        rig.act(Action::CloseTab(tab));
        assert!(rig.front.firestore_tab().is_none());
        open(&mut rig, &picker, file);
        let other = front(&rig);
        assert_eq!((said(&rig), rig.sent()), (String::new(), 0));
        assert_eq!(status(&mut rig, other).len(), 1);
        let orders = rig.root().at("orders");
        assert_eq!(rig.collection(other).spot(), &orders);
    }

    #[test]
    fn the_name_of_the_file_is_plain_and_nothing_of_a_file_is_in_a_debug_form() {
        covers!("FS-214", "SEC-091");
        let (mut rig, _, picker) = written();
        rig.put("..\\CON: \u{202e}*?/a", json!({}));
        let tab = rig.open("..\\CON: \u{202e}*?");
        save(&mut rig, &picker, tab);
        assert_eq!(picker.save_requests(), ["query-CON.json"]);
        let odd = rig.open("\u{65e5}\u{672c}");
        save(&mut rig, &picker, odd);
        assert_eq!(picker.save_requests()[1], "query.json");

        let bytes = format!("{{\"{SECRET}\": 1}}").into_bytes();
        let name = format!("{SECRET}.json");
        picker.choose_files(vec![FakeFileSource::new(&name, bytes)]);
        rig.ask(Reading::OpenFile);
        rig.spawner.run_until_stalled();
        let form = format!("{:?}", rig.front.firestore.filing);
        assert_eq!(form, "filing { opening: true, saving: false, .. }");
        // What is waiting there was read, and its own form does not tell it either.
        rig.settle();
        assert!(said(&rig).contains(SECRET), "the user is told which file");
        let form = format!("{:?}", rig.front.firestore);
        assert!(!form.contains(SECRET), "{form}");
    }

    // ----- the saved queries in a file (FS-058) -------------------------------------------------

    fn deed(rig: &mut Rig, deed: LibraryDeed) {
        rig.read(Reading::Library(deed));
    }

    fn names(rig: &Rig) -> Vec<String> {
        let saved = rig.front.firestore.library.saved().unwrap();
        let queries = saved.ready().unwrap().queries.iter();
        queries.map(|it| it.name.clone()).collect()
    }

    /// The query written in `tab`, saved, and the file of the saved queries.
    fn saved_file(rig: &mut Rig, picker: &FakeFilePicker, tab: TabId) -> String {
        deed(rig, LibraryDeed::SaveNow(tab));
        let (sink, contents) = FakeFileSink::new();
        picker.choose_save(Some(sink));
        deed(rig, LibraryDeed::SaveToFile(None));
        String::from_utf8(contents.get().unwrap()).unwrap()
    }

    fn choose(rig: &mut Rig, picker: &FakeFilePicker, contents: &str) {
        let file = FakeFileSource::new("mine.json", contents.as_bytes().to_vec());
        picker.choose_files(vec![file]);
        deed(rig, LibraryDeed::OpenFromFile);
    }

    fn asked(rig: &mut Rig) -> &mut Importing {
        rig.front.firestore.filing.importing.as_mut().unwrap()
    }

    #[test]
    fn the_saved_queries_of_a_file_are_brought_in_once_the_user_has_chosen() {
        covers!("FS-058");
        let (mut rig, tab, picker) = written();
        let file = saved_file(&mut rig, &picker, tab);
        assert_eq!(picker.save_requests(), ["firecraft-queries.json"]);
        assert!(
            rig.front
                .firestore
                .library
                .done
                .take()
                .unwrap()
                .starts_with('1')
        );
        let before = names(&rig);

        choose(&mut rig, &picker, &file);
        // One that is saved here waits for a choice, and Import alone does nothing.
        assert!(asked(&mut rig).refusal().is_some());
        rig.read(Reading::Import(true));
        assert!(!asked(&mut rig).is_sending());
        asked(&mut rig).existing = Some(Existing::Skip);
        assert!(asked(&mut rig).refusal().is_some(), "nothing would change");
        rig.read(Reading::Import(false));
        assert!(rig.front.firestore.filing.importing.is_none());
        assert_eq!(names(&rig), before);

        choose(&mut rig, &picker, &file);
        asked(&mut rig).existing = Some(Existing::Copy);
        rig.read(Reading::Import(true));
        assert!(rig.front.firestore.filing.importing.is_none());
        // It is listed at once, under a name of its own.
        assert_eq!(
            names(&rig),
            [before[0].clone(), format!("{} (2)", before[0])]
        );
        assert!(rig.front.firestore.library.done.is_some());
        assert_eq!(rig.sent(), 0);
    }

    #[test]
    fn a_connection_that_could_be_two_is_asked_about_and_left_open_until_it_is_chosen() {
        covers!("FS-058");
        let (mut rig, tab, picker) = written();
        let file = saved_file(&mut rig, &picker, tab);
        let (_, first) = file.split_once("\"id\": \"").unwrap();
        let connection = rig.connection.clone();
        assert!(first.contains(&connection));
        let other = "99999999-9999-4999-8999-999999999999";
        rig.add_emulator("demo-project", "There");
        rig.settle();
        choose(&mut rig, &picker, &file.replace(&connection, other));
        let importing = asked(&mut rig);
        importing.existing = Some(Existing::Replace);
        let of = importing.review.ambiguous[0].clone();
        assert_eq!((of.candidates.len(), importing.chosen(&of)), (2, None));
        assert_eq!(importing.unresolved(), 1);
        importing.choose(0, Some(1));
        assert_eq!(
            (importing.chosen(&of), importing.unresolved()),
            (Some(1), 0)
        );
        importing.choose(0, None);
        assert_eq!(importing.unresolved(), 1);
        importing.choose(0, Some(1));
        rig.read(Reading::Import(true));
        let saved = rig.front.firestore.library.saved().unwrap();
        let ScopeView::Databases(all) = &saved.ready().unwrap().queries[0].scope else {
            panic!("another scope");
        };
        assert_eq!(all[0].connection, of.candidates[1].id);
    }

    #[test]
    fn a_file_that_cannot_be_brought_in_asks_nothing_and_says_why() {
        covers!("FS-058", "SEC-061", "SEC-091");
        let (mut rig, tab, picker) = written();
        let file = saved_file(&mut rig, &picker, tab);
        let before = names(&rig);
        let bad = [
            String::from("nothing"),
            String::from("{\"firecraft\": \"settings\", \"formatVersion\": 2}"),
            file.replace("\"formatVersion\": 2", "\"formatVersion\": 3"),
            file.replace("\"name\"", "\"nome\""),
            file.replace("\"scope\": {", &format!("\"scope\": {{\"{SECRET}\": 1,")),
        ];
        for contents in bad {
            assert_ne!(contents, file);
            rig.front.firestore.library.problem = None;
            choose(&mut rig, &picker, &contents);
            assert!(rig.front.firestore.filing.importing.is_none());
            assert!(
                said(&rig).contains("mine.json was not imported"),
                "{}",
                said(&rig)
            );
            assert!(!said(&rig).contains(SECRET));
        }
        assert_eq!(names(&rig), before);
        choose(&mut rig, &picker, &file.replace(&before[0], SECRET));
        let importing = asked(&mut rig);
        assert_eq!(importing.review.queries[0].name, SECRET);
        let form = format!("{importing:?}") + &format!("{:?}", rig.front.firestore);
        assert!(!form.contains(SECRET), "{form}");
        let deed = LibraryDeed::SaveToFile(Some(SECRET.to_owned()));
        assert!(!format!("{:?}", Reading::Library(deed)).contains(SECRET));
    }
}
