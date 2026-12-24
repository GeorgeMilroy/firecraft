//! The preview of a collapsed record (UX-209) and its template language (UX-210), as pure
//! functions: what a template writes, where one that does not parse breaks and why
//! (`previews.template_invalid`), and that rendering any record is inert text on one line
//! (SEC-030).
//!
//! The properties, many generated cases each, are marked as unit tests: UX-210's and SEC-030's
//! Verify cells name U, not P.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    reason = "a failed unwrap or assertion is how a test reports"
)]

use firecraft_model::firestore::{
    DatabaseName, DocumentPath, FieldPath, FieldPathRule, GeoPoint, Map, Reference, Timestamp,
    Value,
};
use firecraft_model::outside::{ELLIPSIS, MARK};
use firecraft_testkit::covers;
use firecraft_ui_core::data_views::previews::{
    PathStep, PreviewMode, PreviewRecord, Previewing, RecordPreview, SystemField, Template,
    TemplatePath, TemplateRule, one_line, preview_line,
};
use firecraft_ui_core::data_views::rows::MetaValue;
use firecraft_ui_core::data_views::settings::DisplaySettings;
use firecraft_ui_core::data_views::value::ShowContext;

fn this() -> DatabaseName {
    DatabaseName::new("demo-project", "(default)").unwrap()
}

fn string(text: &str) -> Value {
    Value::String(text.to_owned())
}

fn map(entries: &[(&str, Value)]) -> Map {
    entries
        .iter()
        .map(|(name, value)| ((*name).to_owned(), value.clone()))
        .collect()
}

fn order() -> Map {
    map(&[
        ("name", string("Ada Lovelace")),
        ("total", Value::Double(1234.5)),
        ("count", Value::Integer(3)),
        (
            "at",
            Value::Timestamp(Timestamp::new(1_714_566_896, 789_012_000).unwrap()),
        ),
        (
            "items",
            Value::Array(vec![
                Value::Map(map(&[("sku", string("A-1"))])),
                Value::Map(map(&[("sku", string("B-2"))])),
            ]),
        ),
        ("order id", string("o-77")),
        ("address", Value::Map(map(&[("city", string("London"))]))),
    ])
}

fn render(template: &str, fields: &Map, system: &[(SystemField, MetaValue)]) -> String {
    let settings = DisplaySettings::default();
    let this = this();
    let cx = ShowContext {
        settings: &settings,
        this: &this,
        system: None,
    };
    Template::parse(template)
        .unwrap_or_else(|error| panic!("{template:?}: {error:?}"))
        .render(&PreviewRecord { fields, system }, &cx)
}

fn refused(template: &str) -> (TemplateRule, usize) {
    let error = Template::parse(template).expect_err(template);
    (error.rule, error.at)
}

#[test]
fn a_template_writes_fields_system_fields_formats_and_braces() {
    covers!("UX-210");
    let fields = order();
    let system = [
        (SystemField::Path, MetaValue::Value(string("orders/o-77"))),
        (SystemField::ReadTime, MetaValue::NotKnown),
        (SystemField::Id, MetaValue::Value(string("o-77"))),
    ];
    assert_eq!(
        render("{name} ({$id}) at {$path}", &fields, &system),
        "Ada Lovelace (o-77) at orders/o-77"
    );
    // A number with fixed fraction digits, a timestamp with a pattern of UX-212.
    assert_eq!(render("{total|.2}", &fields, &system), "1234.50");
    assert_eq!(render("{count|.1}", &fields, &system), "3.0");
    assert_eq!(render("{at|yyyy-MM-dd}", &fields, &system), "2024-05-01");
    assert_eq!(
        render("{at|'on' dd/MM/yyyy HH:mm}", &fields, &system),
        "on 01/05/2024 12:34"
    );
    // An array's element, a backquoted segment, a nested field.
    assert_eq!(render("{items[1].sku}", &fields, &system), "B-2");
    assert_eq!(render("{`order id`}", &fields, &system), "o-77");
    assert_eq!(render("{address.city}", &fields, &system), "London");
    // Doubled braces are braces; a missing field writes nothing; a format that does not fit
    // the type leaves the value as displayed.
    assert_eq!(render("{{{name}}}", &fields, &system), "{Ada Lovelace}");
    assert_eq!(render("[{missing}]", &fields, &system), "[]");
    assert_eq!(render("{items[9].sku}|", &fields, &system), "|");
    assert_eq!(render("{name|.2}", &fields, &system), "Ada Lovelace");
    // A system field not supplied writes nothing; one not known for the record says so.
    assert_eq!(render("<{$size}>", &fields, &system), "<>");
    assert_eq!(render("{$readTime}", &fields, &system), "not known");
    assert_eq!(render("", &fields, &system), "");
}

#[test]
fn every_system_field_is_read_by_its_exact_name() {
    covers!("UX-210", "FS-203");
    for (name, field) in [
        ("id", SystemField::Id),
        ("path", SystemField::Path),
        ("createTime", SystemField::CreateTime),
        ("updateTime", SystemField::UpdateTime),
        ("readTime", SystemField::ReadTime),
        ("size", SystemField::Size),
    ] {
        assert_eq!(SystemField::from_name(name), Some(field), "{name}");
    }
    for name in ["createtime", "create_time", "CreateTime", "ID", "", "name"] {
        assert_eq!(SystemField::from_name(name), None, "{name}");
    }
}

#[test]
fn a_template_that_does_not_parse_says_why_and_where() {
    covers!("UX-210");
    assert_eq!(refused("Hello {name"), (TemplateRule::Unclosed, 7));
    assert_eq!(refused("a } b"), (TemplateRule::LoneClosing, 3));
    assert_eq!(refused("x{}"), (TemplateRule::Empty, 2));
    assert_eq!(refused("{|.2}"), (TemplateRule::Empty, 1));
    assert_eq!(refused("{$created}"), (TemplateRule::UnknownSystemField, 2));
    assert_eq!(
        refused("{a.1b}"),
        (TemplateRule::Path(FieldPathRule::UnquotedCharacter), 4)
    );
    assert_eq!(
        refused("ab {a..b}"),
        (TemplateRule::Path(FieldPathRule::EmptySegment), 7)
    );
    assert_eq!(refused("{items[x]}"), (TemplateRule::Index, 7));
    assert_eq!(refused("{items[1]x}"), (TemplateRule::AfterIndex, 10));
    assert_eq!(
        refused("{[0]}"),
        (TemplateRule::Path(FieldPathRule::EmptySegment), 2)
    );
    assert_eq!(refused("{total|}"), (TemplateRule::EmptyFormat, 7));
    assert_eq!(refused("{total|.7}"), (TemplateRule::FractionDigits, 8));
    assert_eq!(refused("{total|.x}"), (TemplateRule::FractionDigits, 8));
    assert_eq!(refused("{a{b}}"), (TemplateRule::Unclosed, 1));
    let error = Template::parse("{").unwrap_err();
    assert_eq!(
        error.to_error().code().as_str(),
        "previews.template_invalid"
    );
    assert!(
        error.message().contains("character 1"),
        "{}",
        error.message()
    );
    // A brace or a bar inside backquotes is part of the name.
    assert!(Template::parse("{`a}|b`}").is_ok());
}

#[test]
fn a_path_reads_fields_and_elements() {
    covers!("UX-210");
    let text: Vec<char> = "items[0][1].`a b`.c".chars().collect();
    let path = TemplatePath::parse(&text, 0).unwrap();
    assert_eq!(
        path.steps(),
        [
            PathStep::Field(String::from("items")),
            PathStep::Index(0),
            PathStep::Index(1),
            PathStep::Field(String::from("a b")),
            PathStep::Field(String::from("c")),
        ]
    );
    let fields = order();
    let text: Vec<char> = "items[0].sku".chars().collect();
    assert_eq!(
        TemplatePath::parse(&text, 0).unwrap().value_in(&fields),
        Some(&string("A-1"))
    );
}

#[test]
fn output_is_inert_on_one_line_and_cut_at_1000_characters() {
    covers!("UX-210", "SEC-030");
    let fields = map(&[
        ("text", string("one\ntwo\u{202E}three\u{0007}")),
        ("long", string(&"x".repeat(2_000))),
    ]);
    let line = render("{text}", &fields, &[]);
    assert!(!line.contains('\n'), "{line:?}");
    assert!(line.contains(MARK), "{line:?}");
    assert!(!line.chars().any(firecraft_model::must_escape), "{line:?}");
    // The template's own text is made inert as well.
    let line = render("a\u{202E}b", &fields, &[]);
    assert!(!line.chars().any(firecraft_model::must_escape), "{line:?}");
    let line = render("{long}{long}", &fields, &[]);
    assert_eq!(line.chars().count(), 1_001);
    assert!(line.ends_with(ELLIPSIS));
}

#[test]
fn the_preview_line_follows_the_choice() {
    covers!("UX-210");
    let settings = DisplaySettings::default();
    let this = this();
    let cx = ShowContext {
        settings: &settings,
        this: &this,
        system: None,
    };
    let fields = order();
    let record = PreviewRecord {
        fields: &fields,
        system: &[],
    };
    assert_eq!(preview_line(&RecordPreview::None, None, &record, &cx), None);
    let whole = preview_line(&RecordPreview::Whole, None, &record, &cx).unwrap();
    assert!(whole.starts_with('{'), "{whole}");
    assert!(whole.contains("Ada Lovelace"), "{whole}");
    let chosen = RecordPreview::Fields(vec![
        FieldPath::parse("name").unwrap(),
        FieldPath::parse("missing").unwrap(),
        FieldPath::parse("address.city").unwrap(),
    ]);
    assert_eq!(
        preview_line(&chosen, None, &record, &cx).unwrap(),
        "name: Ada Lovelace, address.city: London"
    );
    let template = Template::parse("{name}!").unwrap();
    assert_eq!(
        preview_line(
            &RecordPreview::Template(String::from("{name}!")),
            Some(&template),
            &record,
            &cx
        )
        .unwrap(),
        "Ada Lovelace!"
    );
    // A template that did not parse shows no line.
    assert_eq!(
        preview_line(
            &RecordPreview::Template(String::from("{")),
            None,
            &record,
            &cx
        ),
        None
    );
}

// ----- Properties ------------------------------------------------------------------------------
//
// Many generated cases from a fixed seed, so that every run checks the same ones. The `ui`
// crate's tests do not have the test kit's property library (its `property` feature), so the
// cases come from a small generator here.

/// A fixed-seed generator of cases (xorshift).
struct Cases(u64);

impl Cases {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    fn below(&mut self, bound: usize) -> usize {
        (self.next() % bound.max(1) as u64) as usize
    }

    fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[self.below(items.len())]
    }
}

/// Characters that break text handling: controls, format and direction characters, line and
/// paragraph separators, combining marks, private use, astral characters, and the template's
/// own punctuation.
const HOSTILE: &[char] = &[
    '\u{0}',
    '\u{7}',
    '\t',
    '\n',
    '\r',
    '\u{7F}',
    '\u{85}',
    '\u{200B}',
    '\u{200E}',
    '\u{202E}',
    '\u{2066}',
    '\u{2028}',
    '\u{2029}',
    '\u{FEFF}',
    '\u{0301}',
    '\u{E000}',
    '\u{1F600}',
    'é',
    'ש',
    'ب',
    '中',
    '{',
    '}',
    '`',
    '\\',
    '|',
    '[',
    ']',
    '$',
    '.',
    ' ',
    'a',
    'Z',
    '0',
    '9',
    '_',
];

/// The pieces of the language, so that many templates parse and many break each rule.
const PIECES: &[&str] = &[
    "{",
    "}",
    "{{",
    "}}",
    "{name}",
    "{items[0].sku}",
    "{`a}b`}",
    "{$id}",
    "{$readTime}",
    "{$createTime|yyyy}",
    "{total|.2}",
    "{total|.9}",
    "{at|'x'HH}",
    "{a..b}",
    "{[0]}",
    "|",
    "[",
    "]",
    "`",
    "\\",
    ".",
    "$",
    "plain ",
];

fn hostile_text(cases: &mut Cases, most: usize) -> String {
    let length = cases.below(most.saturating_add(1));
    (0..length).map(|_| *cases.pick(HOSTILE)).collect()
}

fn template_text(cases: &mut Cases) -> String {
    let pieces = cases.below(12);
    (0..pieces)
        .map(|_| {
            if cases.below(3) == 0 {
                hostile_text(cases, 6)
            } else {
                (*cases.pick(PIECES)).to_owned()
            }
        })
        .collect()
}

fn value(cases: &mut Cases, depth: usize) -> Value {
    let kinds = if depth == 0 { 10 } else { 12 };
    match cases.below(kinds) {
        0 => Value::Null,
        1 => Value::Boolean(cases.below(2) == 0),
        2 => Value::Integer(cases.next() as i64),
        3 => Value::Double(f64::from_bits(cases.next())),
        4 => Value::Timestamp(
            Timestamp::new(
                -62_135_596_800 + (cases.next() % 315_537_897_599) as i64,
                (cases.next() % 1_000_000_000) as u32,
            )
            .unwrap(),
        ),
        5 => Value::String(hostile_text(cases, 40)),
        6 => Value::Bytes((0..cases.below(20)).map(|_| cases.next() as u8).collect()),
        7 => Value::Reference(Reference {
            database: this(),
            path: DocumentPath::parse("a/b").unwrap(),
        }),
        8 => Value::GeoPoint(GeoPoint {
            latitude: (cases.below(181) as f64) - 90.0,
            longitude: (cases.below(361) as f64) - 180.0,
        }),
        9 => Value::Vector(
            (0..cases.below(4))
                .map(|_| f64::from_bits(cases.next()))
                .collect(),
        ),
        10 => Value::Array(
            (0..cases.below(4))
                .map(|_| value(cases, depth - 1))
                .collect(),
        ),
        _ => Value::Map(record(cases, depth - 1)),
    }
}

fn record(cases: &mut Cases, depth: usize) -> Map {
    const NAMES: &[&str] = &["name", "items", "total", "sku", "a}b", "at"];
    (0..cases.below(6))
        .map(|_| {
            let name = if cases.below(4) == 0 {
                hostile_text(cases, 6)
            } else {
                (*cases.pick(NAMES)).to_owned()
            };
            (name, value(cases, depth))
        })
        .collect()
}

/// How many cases each property checks.
const CASES: usize = 2_000;

#[test]
fn any_template_parses_or_is_refused_with_a_position() {
    covers!("UX-210");
    let mut cases = Cases(0x00A4_C004);
    let mut parsed = 0;
    for _ in 0..CASES {
        let text = template_text(&mut cases);
        match Template::parse(&text) {
            Ok(_) => parsed += 1,
            Err(error) => {
                let length = text.chars().count();
                assert!(
                    (1..=length.max(1)).contains(&error.at),
                    "position {} in {text:?} of {length} characters",
                    error.at
                );
                assert_eq!(
                    error.to_error().code().as_str(),
                    "previews.template_invalid"
                );
                assert!(!error.message().is_empty());
            }
        }
    }
    // The cases reach both outcomes.
    assert!(parsed > CASES / 10 && parsed < CASES, "{parsed} parsed");
}

#[test]
fn rendering_any_record_is_inert_text_on_one_line() {
    covers!("UX-210", "SEC-030");
    let mut cases = Cases(0x5EC0_0030);
    let settings = DisplaySettings::default();
    let this = this();
    let cx = ShowContext {
        settings: &settings,
        this: &this,
        system: None,
    };
    let mut rendered = 0;
    for _ in 0..CASES {
        let text = template_text(&mut cases);
        let fields = record(&mut cases, 3);
        let system = [
            (
                SystemField::Id,
                MetaValue::Value(Value::String(hostile_text(&mut cases, 20))),
            ),
            (
                SystemField::CreateTime,
                MetaValue::Value(value(&mut cases, 0)),
            ),
            (SystemField::ReadTime, MetaValue::NotKnown),
        ];
        if let Ok(template) = Template::parse(&text) {
            rendered += 1;
            let line = template.render(
                &PreviewRecord {
                    fields: &fields,
                    system: &system,
                },
                &cx,
            );
            assert!(
                !line.chars().any(firecraft_model::must_escape),
                "{text:?} gave {line:?}"
            );
            assert!(!line.contains('\n'));
            assert!(line.chars().count() <= 1_001);
        }
    }
    assert!(rendered > CASES / 10, "{rendered} rendered");
}

#[test]
fn doubled_braces_and_plain_text_render_as_themselves() {
    covers!("UX-210");
    let mut cases = Cases(0x0B2A_CE55);
    let settings = DisplaySettings::default();
    let this = this();
    let cx = ShowContext {
        settings: &settings,
        this: &this,
        system: None,
    };
    for _ in 0..CASES {
        let text = hostile_text(&mut cases, 30);
        let escaped = text.replace('{', "{{").replace('}', "}}");
        let template = Template::parse(&escaped).unwrap();
        let line = template.render(
            &PreviewRecord {
                fields: &Map::new(),
                system: &[],
            },
            &cx,
        );
        assert_eq!(line, one_line(&text), "{text:?}");
    }
}

#[test]
fn what_is_written_is_a_preview_or_says_why_not() {
    covers!("UX-210");
    let fields = PreviewMode::Fields
        .written(" name , `a,b`, name ,")
        .unwrap();
    let paths = |paths: &[&[&str]]| {
        let path = |segments: &&[&str]| {
            let segments = segments.iter().map(|it| (*it).to_owned()).collect();
            FieldPath::new(segments).unwrap()
        };
        RecordPreview::Fields(paths.iter().map(path).collect())
    };
    assert_eq!(fields, paths(&[&["name"], &["a,b"]]), "each once");
    let refused = |mode: PreviewMode, text: &str| mode.written(text).unwrap_err();
    assert!(refused(PreviewMode::Fields, "name, a..b").contains("a..b"));
    assert!(refused(PreviewMode::Fields, " , ").contains("path of a field"));
    let many: Vec<String> = (0..51).map(|at| format!("f{at}")).collect();
    assert!(refused(PreviewMode::Fields, &many.join(",")).contains("50"));
    let long = refused(PreviewMode::Fields, &format!("{0}.{0}", "x".repeat(1_200)));
    assert!(long.contains("1,500") && long.len() < 100, "{long}");
    let unclosed = refused(PreviewMode::Template, "Total: {total");
    assert!(unclosed.contains("character 8"), "{unclosed}");
    assert!(refused(PreviewMode::Template, "").contains("template"));
    assert!(refused(PreviewMode::Template, &"x".repeat(2_001)).contains("2000"));
    // Each reads back from what is kept of it.
    for preview in [
        fields,
        RecordPreview::None,
        RecordPreview::Whole,
        PreviewMode::Template.written("{total|.2}").unwrap(),
    ] {
        let kept = preview.as_kept();
        assert_eq!(RecordPreview::from_kept(&kept), Some(preview));
    }
}

#[test]
fn many_large_values_are_not_written_past_what_is_shown() {
    covers!("UX-210");
    let fields = map(&[
        ("large", string(&"x".repeat(100_000))),
        ("last", string("end")),
    ]);
    let paths = ["large", "last"].map(|name| FieldPath::of(name).unwrap());
    let writes = Previewing::new(RecordPreview::Fields(paths.to_vec()).into());
    let (settings, this) = (DisplaySettings::default(), this());
    let cx = ShowContext {
        settings: &settings,
        this: &this,
        system: None,
    };
    let record = PreviewRecord {
        fields: &fields,
        system: &[],
    };
    let line = writes.line(&record, &cx).unwrap();
    assert_eq!(line.chars().count(), 1_001);
    assert!(!writes.uses(SystemField::Size));
    let sized = Previewing::new(RecordPreview::Template("{$size}".into()).into());
    assert!(sized.uses(SystemField::Size) && !sized.uses(SystemField::Path));
}
