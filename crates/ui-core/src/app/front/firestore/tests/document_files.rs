//! A document saved to a file and loaded from one (FS-221): a file changes nothing remotely, takes
//! the place of nothing typed without a question, and is refused whole when it cannot be read.

#[cfg(test)]
mod a_document_of_a_file {
    use std::sync::Arc;

    use firecraft_engine::commands::firestore_writes::ValuesFrom;
    use firecraft_model::error_code;
    use firecraft_model::firestore::{Edition, FieldPath};
    use firecraft_model::{Category, Error};
    use firecraft_ports::fakes::{FakeFilePicker, FakeFileSink, FakeFileSource};
    use firecraft_testkit::covers;
    use serde_json::{Value as Json, json};

    use super::super::{Reading, Rig};
    use crate::app::front::firestore::document_files::{FileDeed, max_file_bytes};
    use crate::app::front::firestore::drafts::Form;
    use crate::app::front::firestore::edit::Edit;
    use crate::app::front::firestore::spot::Spot;
    use crate::app::front::firestore::writing::{Answer, Sheet, WriteDeed};
    use crate::app::workspace::model::TabId;
    use crate::data_views::editors::Draft;
    use crate::data_views::json::max_text_bytes;

    const ALICE: &str = "users/alice";

    fn with_picker() -> (Rig, TabId, Spot, FakeFilePicker) {
        let (mut rig, tab, spot) = Rig::with_alice();
        let picker = FakeFilePicker::new();
        rig.front.files = Some(Arc::new(picker.clone()));
        (rig, tab, spot, picker)
    }

    fn save(rig: &mut Rig, picker: &FakeFilePicker, deed: FileDeed) -> Option<Vec<u8>> {
        let (sink, contents) = FakeFileSink::new();
        picker.choose_save(Some(sink));
        rig.read(Reading::DocumentFile(deed));
        contents.get()
    }

    fn load(rig: &mut Rig, picker: &FakeFilePicker, edit: u64, bytes: impl Into<Vec<u8>>) {
        picker.choose_files(vec![FakeFileSource::new("mine.json", bytes.into())]);
        rig.read(Reading::DocumentFile(FileDeed::Load(edit)));
    }

    fn edited(rig: &Rig, edit: u64) -> &Edit {
        rig.front.firestore.writing.edit(edit).unwrap()
    }

    fn said(rig: &mut Rig) -> String {
        let news = rig.news();
        let texts: Vec<String> = news.into_iter().map(|news| news.text).collect();
        texts.join(" ")
    }

    fn file_of(data: &Json) -> Vec<u8> {
        let file = json!({
            "firecraft": "export",
            "formatVersion": 1,
            "service": "firestore",
            "documents": [{
                "path": "elsewhere/other",
                "createTime": "2020-01-02T03:04:05Z",
                "updateTime": "2021-01-02T03:04:05Z",
                "data": data,
            }],
        });
        file.to_string().into_bytes()
    }

    #[test]
    fn a_document_goes_to_a_file_with_its_header_and_comes_back_as_it_was() {
        covers!("FS-221", "SEC-091");
        let (mut rig, tab, spot, picker) = with_picker();
        let deed = FileDeed::Save {
            tab,
            line: None,
            spot: spot.clone(),
        };
        let file = save(&mut rig, &picker, deed).unwrap();
        assert_eq!(picker.save_requests(), ["document-alice.json"]);
        assert!(said(&mut rig).contains("was saved to the file"));
        let read: Json = serde_json::from_slice(&file).unwrap();
        assert_eq!(read["firecraft"], json!("export"));
        assert_eq!(read["formatVersion"], json!(1));
        assert_eq!(read["service"], json!("firestore"));
        assert!(read["exportedAt"].is_string());
        let document = &read["documents"][0];
        assert_eq!(document["path"], json!(ALICE));
        assert!(document["updateTime"].is_string());
        // Every type is kept: the large integer, the double that is no number, and minus zero.
        assert_eq!(document["data"]["nan"], json!({"$double": "NaN"}));

        let edit = rig.edit(tab, &spot);
        load(&mut rig, &picker, edit, file);
        let edit = edited(&rig, edit);
        assert!(!edit.verdict().changed, "the same document");
        assert_eq!(
            edit.verdict().fault.as_ref().map(|it| it.said.clone()),
            None
        );
        assert_eq!(edit.from_file().unwrap().name, "mine.json");
        assert_eq!(rig.sent(), 0);
        let debug = format!("{:?}", rig.front.firestore.writing);
        assert!(!debug.contains("mine.json") && !debug.contains("Alice"));
    }

    #[test]
    fn a_loaded_file_is_shown_and_sends_nothing_before_it_is_saved() {
        covers!("FS-221");
        let (mut rig, tab, spot, picker) = with_picker();
        let edit = rig.edit(tab, &spot);
        load(&mut rig, &picker, edit, file_of(&json!({"name": "Loaded"})));
        assert_eq!((rig.sent(), rig.commits()), (0, 0));
        let state = edited(&rig, edit);
        assert_eq!(state.drafts().borrow().form(), Form::Json);
        // What the file says of another place is kept to be shown, and the document stays itself.
        let from = state.from_file().unwrap();
        assert_eq!(from.path.format(), "elsewhere/other");
        assert!(from.created.is_some() && from.updated.is_some());
        assert_eq!(state.path().format(), ALICE);
        let version = state.opened().clone();
        let this = state.this();
        let loaded = state.loaded(&version, &this);
        assert_eq!(loaded.from, ValuesFrom::File);

        rig.send(edit);
        assert_eq!(rig.commits(), 1);
        assert_eq!(
            rig.held(ALICE),
            Some(json!({"name": {"stringValue": "Loaded"}}))
        );
        assert_eq!(rig.held("elsewhere/other"), None);
    }

    #[test]
    fn what_is_typed_is_replaced_by_a_file_only_after_a_question() {
        covers!("FS-221", "UX-365");
        let (mut rig, tab, spot, picker) = with_picker();
        let edit = rig.edit(tab, &spot);
        rig.types(edit, "name", Draft::String("typed".to_owned()));
        let file = file_of(&json!({"name": "Loaded"}));
        let name = |rig: &Rig| {
            let fields = edited(rig, edit).verdict().fields.clone().unwrap();
            format!("{:?}", fields.get("name"))
        };
        load(&mut rig, &picker, edit, file.clone());
        assert!(matches!(rig.sheet(), Some(Sheet::Replacing(_))));
        assert!(edited(&rig, edit).from_file().is_none());
        let typed = name(&rig);
        rig.answer_sheet(Answer::No);
        assert!(rig.sheet().is_none());
        assert_eq!(
            (name(&rig), edited(&rig, edit).from_file().is_none()),
            (typed, true)
        );

        load(&mut rig, &picker, edit, file);
        rig.answer_sheet(Answer::Yes);
        assert!(rig.sheet().is_none());
        assert!(edited(&rig, edit).from_file().is_some());
        assert_eq!(rig.commits(), 0);
    }

    #[test]
    fn a_file_that_does_not_fit_is_refused_and_changes_nothing() {
        covers!("FS-221", "SEC-061");
        let (mut rig, tab, spot, picker) = with_picker();
        let edit = rig.edit(tab, &spot);
        let good = String::from_utf8(file_of(&json!({"name": "Loaded"}))).unwrap();
        let max = max_file_bytes(Edition::Standard);
        assert_eq!(
            (max, max_file_bytes(Edition::Enterprise)),
            (16 << 20, 64 << 20)
        );
        let padded = |to: usize| {
            let mut text = good.clone();
            text.push_str(&" ".repeat(to - good.len()));
            text.into_bytes()
        };
        let deep = |levels: usize| {
            let nested = format!("{}{}", r#"{"a":"#.repeat(levels), "1");
            good.replace("\"Loaded\"", &format!("{nested}{}", "}".repeat(levels)))
        };
        let two = good.replace("[{", "[{\"path\": \"a/b\", \"data\": {}}, {");
        let bad: [(Vec<u8>, &str); 9] = [
            (Vec::new(), "not valid JSON"),
            (vec![0xff, 0xfe], "UTF-8"),
            (padded(max + 1), "larger than 16 MiB"),
            (deep(65).into_bytes(), "nested too deep"),
            (deep(100_000).into_bytes(), "nested too deep"),
            (two.into_bytes(), "holds 2 documents"),
            (
                good.replace("\"formatVersion\":1", "\"formatVersion\":99")
                    .into_bytes(),
                "newer version",
            ),
            (b"{\"firecraft\": \"query\"}".to_vec(), "does not begin"),
            (
                good.replace("\"Loaded\"", "{\"$int\": \"x\"}").into_bytes(),
                "name: ",
            ),
        ];
        for (bytes, why) in bad {
            load(&mut rig, &picker, edit, bytes);
            let said = said(&mut rig);
            assert!(said.contains("nothing was changed"), "{why}: {said}");
            assert!(said.contains(why), "{why}: {said}");
            assert!(said.len() < 1_000, "{why}");
            let state = edited(&rig, edit);
            assert!(
                !state.verdict().changed && state.from_file().is_none(),
                "{why}"
            );
        }
        // One of exactly the size that is allowed is read.
        load(&mut rig, &picker, edit, padded(max));
        assert!(edited(&rig, edit).from_file().is_some());
        assert_eq!(rig.sent(), 0);
    }

    #[test]
    fn a_document_larger_than_the_editor_reads_is_refused_with_the_limit() {
        covers!("FS-221", "SEC-061");
        let (mut rig, tab, spot, picker) = with_picker();
        let edit = rig.edit(tab, &spot);
        let most = max_text_bytes(Edition::Standard);
        assert_eq!(most, 4 << 20);
        let around = r#"{"name":""}"#.len() + 100;
        let of = |count: usize| file_of(&json!({"name": "x".repeat(count)}));
        load(&mut rig, &picker, edit, of(most));
        let words = said(&mut rig);
        assert!(words.contains("Written out"), "{words}");
        assert!(
            words.contains("4 MiB") && words.contains("nothing was changed"),
            "{words}"
        );
        let state = edited(&rig, edit);
        assert!(!state.verdict().changed && state.from_file().is_none());
        // Below it the text is taken, and the limit of the document is said there as ever.
        load(&mut rig, &picker, edit, of(most - around));
        assert!(edited(&rig, edit).from_file().is_some());
        assert!(!edited(&rig, edit).can_be_saved());
    }

    #[test]
    fn a_value_that_is_not_edited_survives_the_round_and_cannot_be_changed_by_a_file() {
        covers!("FS-221", "FS-094");
        let (mut rig, _, _, picker) = with_picker();
        let vector = json!({"mapValue": {"fields": {
            "__type__": {"stringValue": "__vector__"},
            "value": {"arrayValue": {"values": [{"doubleValue": 1.5}, {"doubleValue": 2}]}},
        }}});
        rig.put(
            "users/vec",
            json!({"v": vector, "n": {"integerValue": "1"}}),
        );
        let tab = rig.open("users/vec");
        let spot = rig.root().at("users/vec");
        let deed = FileDeed::Save {
            tab,
            line: None,
            spot: spot.clone(),
        };
        let file = String::from_utf8(save(&mut rig, &picker, deed).unwrap()).unwrap();
        assert!(file.contains("$vector"));
        let edit = rig.edit(tab, &spot);
        load(&mut rig, &picker, edit, file.clone());
        assert!(!edited(&rig, edit).verdict().changed);
        load(&mut rig, &picker, edit, file.replace("1.5", "2.5"));
        let verdict = edited(&rig, edit).verdict();
        assert!(verdict.fault.is_some());
        assert!(!edited(&rig, edit).can_be_saved());
    }

    #[test]
    fn what_is_typed_is_saved_to_a_file_without_the_time_of_what_was_read() {
        covers!("FS-221");
        let (mut rig, tab, spot, picker) = with_picker();
        let edit = rig.edit(tab, &spot);
        rig.types(edit, "name", Draft::String("typed".to_owned()));
        let file = save(&mut rig, &picker, FileDeed::SaveTyped(edit)).unwrap();
        let read: Json = serde_json::from_slice(&file).unwrap();
        assert_eq!(read["documents"][0]["data"]["name"], json!("typed"));
        assert!(read["documents"][0].get("updateTime").is_none());
        // What cannot be read back is not written.
        rig.types(edit, "big", Draft::Integer("x".to_owned()));
        assert!(save(&mut rig, &picker, FileDeed::SaveTyped(edit)).is_none());
        assert!(said(&mut rig).contains("cannot be read yet"));
        assert_eq!(rig.sent(), 0);
    }

    #[test]
    fn a_cancel_says_nothing_and_a_failure_and_a_lost_editor_say_so() {
        covers!("FS-221");
        let (mut rig, tab, spot, picker) = with_picker();
        let edit = rig.edit(tab, &spot);
        rig.read(Reading::DocumentFile(FileDeed::Load(edit)));
        rig.read(Reading::DocumentFile(FileDeed::SaveTyped(edit)));
        assert_eq!(said(&mut rig), "");
        let file = FakeFileSource::new("mine.json", b"{}".to_vec());
        let full = Error::new(Category::Internal, error_code!("storage.full"));
        file.faults().fail_next(FakeFileSource::READ, full);
        picker.choose_files(vec![file]);
        rig.read(Reading::DocumentFile(FileDeed::Load(edit)));
        assert!(said(&mut rig).contains("storage.full"));

        // The editor is closed while the file is chosen.
        let file = file_of(&json!({"name": "Loaded"}));
        picker.choose_files(vec![FakeFileSource::new("mine.json", file)]);
        rig.ask(Reading::DocumentFile(FileDeed::Load(edit)));
        rig.write(WriteDeed::Discard(edit));
        assert!(said(&mut rig).contains("not being edited any more"));
        assert_eq!(rig.commits(), 0);
    }

    #[test]
    fn what_was_read_in_part_is_not_saved_as_the_document() {
        covers!("FS-221");
        let (mut rig, _, spot, picker) = with_picker();
        let tab = rig.open("users");
        let of = rig.front.firestore.collection_mut(tab).unwrap();
        let query = of.builder.checked(Edition::Standard).query.clone().unwrap();
        of.builder.put(&firecraft_model::firestore::query::Query {
            projection: Some(vec![FieldPath::of("name").unwrap()]),
            ..query
        });
        rig.read(Reading::Run(tab));
        let deed = FileDeed::Save {
            tab,
            line: None,
            spot,
        };
        assert!(save(&mut rig, &picker, deed).is_none());
        assert!(said(&mut rig).contains("Only some fields"));
        assert!(picker.save_requests().is_empty());
    }
}
