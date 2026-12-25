//! The large read (PRD-015, SEC-059) through every command that reads documents page by page: a
//! listing, a query, a run on several targets and a saved query; and what a read counts when its
//! command is cancelled (FS-140).

use firecraft_testkit::standins::firestore::{FirestoreAnswer, FirestoreRequest, recorded};

use super::queries::{Streamed, answer, found, run_query_at, users_query};
use super::*;
use crate::store_tests::{put_newer_settings, put_settings, spoil_settings};
use crate::{CONFIRMATION_REQUIRED, Options};

const QUERY: &str = "firestore.documents.query";
const LIST: &str = "firestore.documents.list";
const MANY: &str = "firestore.queries.run_many";
const SAVED: &str = "firestore.queries.run";

/// The lists `confirm` and `confirm_with` of a refusal, and its fact `items`.
fn asked(error: &Error) -> (Value, Value, Option<u64>) {
    assert_eq!(error.code(), CONFIRMATION_REQUIRED);
    let list = |name: &str| -> Value {
        error
            .fact(name)
            .unwrap()
            .as_list()
            .unwrap()
            .iter()
            .map(|item| match item {
                firecraft_model::FactItem::Static(text) => json!(text.as_str()),
                firecraft_model::FactItem::Unsigned(number) => json!(number),
            })
            .collect()
    };
    let items = match error.fact("items") {
        Some(firecraft_model::FactValue::Unsigned(items)) => Some(items),
        _ => None,
    };
    (list("confirm"), list("confirm_with"), items)
}

/// What a read that needs the confirmation `confirm` for `items` in all is refused with.
fn asks(confirm: u64, items: u64) -> (Value, Value, Option<u64>) {
    (json!([confirm]), json!([""]), Some(items))
}

fn users(first: i64, count: i64) -> String {
    let documents: Vec<String> = (first..first.saturating_add(count))
        .map(|n| found(&format!("users/u{n:02}"), n))
        .collect();
    answer(&documents)
}

/// A page of a listing with `count` documents, and more after it.
fn listed(count: usize) -> String {
    let documents: Vec<String> = (0..count)
        .map(|n| {
            format!(
                r#"{{"name":"projects/demo-project/databases/(default)/documents/users/u{n}","createTime":"2026-12-19T10:00:00Z","updateTime":"2026-12-19T10:00:00Z"}}"#
            )
        })
        .collect();
    format!(
        r#"{{"documents":[{}],"nextPageToken":"more"}}"#,
        documents.join(",")
    )
}

impl Rig {
    fn threshold(&self, items: u64) {
        self.ok(
            "settings.set",
            &json!({"key": "safety.large_read_items", "value": items}),
        );
    }

    /// Raises the threshold, which weakens the protection and so asks.
    fn raise_threshold(&self, items: u64) {
        let key = "safety.large_read_items";
        self.confirming("settings.set", &json!({"key": key, "value": items}), key)
            .ok();
    }

    fn confirming(&self, id: &str, params: &Value, confirm: &str) -> Streamed {
        self.stream(id, params, Options::default().confirmed(confirm))
    }

    fn unconfirmed(&self, id: &str, params: &Value) -> Streamed {
        self.stream(id, params, Options::default())
    }

    /// The `limit` of each query sent, in order, forgetting them.
    fn limits(&self) -> Vec<Value> {
        let sent = self.firestore.data_sent();
        self.firestore.forget_sent();
        sent.iter()
            .map(|sent| {
                let body: Value = serde_json::from_str(&sent.body).unwrap();
                body["structuredQuery"]["limit"].clone()
            })
            .collect()
    }

    fn reads(&self) -> Value {
        self.meter()["connections"][0]["figures"].clone()
    }
}

/// A number not less than the threshold confirms, compared as a number; the command reads up to it
/// and asks again past it, naming a number that lets it go on.
#[test]
fn a_number_above_the_threshold_reads_up_to_it_and_then_asks_again() {
    covers!(C: "FS-009");
    let rig = rig();
    let id = rig.real();
    rig.threshold(10);
    let at = run_query_at(GOOGLE, "(default)", "");
    let query = users_query(&json!({}));
    let first = json!({"connection": id, "query": query, "page_size": 20});
    assert_eq!(asked(rig.unconfirmed(QUERY, &first).error()), asks(10, 20));
    for text in ["9", "025", "25.0", "+25", "yes", ""] {
        let refused = rig.confirming(QUERY, &first, text);
        assert_eq!(asked(refused.error()), asks(10, 20), "{text:?}");
    }
    assert!(rig.firestore.data_sent().is_empty());

    rig.firestore.answer(&at, 200, &users(0, 20));
    let page = rig.confirming(QUERY, &first, "25");
    assert_eq!(page.ok()["received"], 20);
    assert_eq!(page.ok()["confirmed_items_reached"], false);
    // What is left of the number is asked for, and no more.
    let mut next = json!({"connection": id, "query": query, "page_size": 20, "loaded": 20,
                          "after": page.ok()["next"], "read_time": page.ok()["first_read_time"]});
    rig.firestore.answer(&at, 200, &users(20, 5));
    let page = rig.confirming(QUERY, &next, "25");
    assert_eq!(page.ok()["loaded"], 25);
    assert_eq!(page.ok()["confirmed_items_reached"], true);
    assert_eq!(page.ok()["more_may_follow"], true);
    assert_eq!(rig.limits(), [json!(20), json!(5)]);
    // Past it, neither that number nor the threshold confirms any more.
    next["loaded"] = json!(25);
    next["after"] = page.ok()["next"].clone();
    for text in ["10", "25"] {
        let refused = rig.confirming(QUERY, &next, text);
        assert_eq!(asked(refused.error()), asks(26, 45), "{text}");
    }
    assert!(rig.firestore.data_sent().is_empty());
    rig.firestore.answer(&at, 200, &users(25, 20));
    let page = rig.confirming(QUERY, &next, "99999999999999999999");
    assert_eq!(page.ok()["loaded"], 45);
}

/// A listing is judged as a query is, with the count loaded that the caller gives back.
#[test]
fn a_listing_asks_before_the_page_that_passes_the_threshold() {
    covers!(C: "FS-009");
    let rig = rig();
    let id = rig.real();
    rig.threshold(15);
    let at = place("GET", GOOGLE, &format!("{ROOT}/users"));
    rig.firestore.answer(&at, 200, &listed(500));
    let whole = json!({"connection": id, "collection": "users", "page_size": 500});
    assert_eq!(asked(&rig.run(LIST, &whole).unwrap_err()), asks(15, 500));
    assert!(rig.firestore.data_sent().is_empty());

    rig.firestore.answer(&at, 200, &listed(10));
    let page = rig.ok(
        LIST,
        &json!({"connection": id, "collection": "users", "page_size": 10}),
    );
    assert_eq!(page["loaded"], 10);
    assert_eq!(page["confirmed_items_reached"], false);
    let next = json!({"connection": id, "collection": "users", "page_size": 10,
                      "page_token": page["next_page_token"], "loaded": page["loaded"]});
    assert_eq!(asked(&rig.run(LIST, &next).unwrap_err()), asks(15, 20));
    rig.firestore.forget_sent();
    rig.firestore.answer(&at, 200, &listed(7));
    let page = rig.confirming(LIST, &next, "17");
    assert_eq!(page.ok()["page_size"], 7);
    assert_eq!(page.ok()["loaded"], 17);
    assert_eq!(page.ok()["confirmed_items_reached"], true);
    assert_eq!(
        rig.firestore.data_sent()[0].query.as_deref(),
        Some("pageSize=7&pageToken=more")
    );
}

/// A document skipped by an offset is billed as one read (FS-044, FS-140), so it counts as one:
/// before the first page, in the number confirmed, and in the total of a later page.
#[test]
fn a_document_an_offset_skips_counts_as_one_item() {
    covers!(C: "FS-009", "FS-044");
    let rig = rig();
    let id = rig.real();
    rig.threshold(10);
    let at = run_query_at(GOOGLE, "(default)", "");
    let query = users_query(&json!({"offset": 5000}));
    let first = json!({"connection": id, "query": query, "page_size": 10});
    // The threshold itself would not reach the first document.
    assert_eq!(
        asked(rig.confirming(QUERY, &first, "10").error()),
        asks(5001, 5010)
    );
    assert!(rig.firestore.data_sent().is_empty());
    rig.firestore.answer(&at, 200, &users(0, 3));
    let page = rig.confirming(QUERY, &first, "5003");
    assert_eq!(page.ok()["received"], 3);
    assert_eq!(page.ok()["confirmed_items_reached"], true);
    assert_eq!(rig.limits(), [json!(3)]);
    // The second page skips nothing again, and what the first skipped was read.
    let small = users_query(&json!({"offset": 8}));
    rig.raise_threshold(20);
    rig.firestore.answer(&at, 200, &users(0, 10));
    let page = rig.unconfirmed(
        QUERY,
        &json!({"connection": id, "query": small, "page_size": 10}),
    );
    let next = json!({"connection": id, "query": small, "page_size": 10, "loaded": 10,
                      "after": page.ok()["next"], "read_time": page.ok()["first_read_time"]});
    assert_eq!(asked(rig.unconfirmed(QUERY, &next).error()), asks(20, 28));
}

/// What is judged is what can come: the page size, or what is left of the query's own limit.
#[test]
fn a_query_whose_own_limit_stays_within_the_threshold_runs_unasked() {
    covers!(C: "FS-009");
    let rig = rig();
    let id = rig.real();
    rig.threshold(10);
    let at = run_query_at(GOOGLE, "(default)", "");
    rig.firestore.answer(&at, 200, &users(0, 5));
    let five = users_query(&json!({"limit": 5}));
    let page = rig.unconfirmed(
        QUERY,
        &json!({"connection": id, "query": five, "page_size": 50}),
    );
    assert_eq!(page.ok()["received"], 5);
    let twelve = users_query(&json!({"limit": 12}));
    let first = json!({"connection": id, "query": twelve, "page_size": 50});
    assert_eq!(asked(rig.unconfirmed(QUERY, &first).error()), asks(10, 12));
    // Once the limit is reached nothing is sent, so nothing is asked.
    rig.firestore.answer(&at, 200, &users(0, 12));
    let page = rig.confirming(QUERY, &first, "12");
    assert_eq!(page.ok()["more_may_follow"], false);
    rig.firestore.forget_sent();
    let cursor = crate::firestore::queries::write_cursor(
        &firecraft_model::firestore::Document {
            path: crate::firestore::document_path("users/u11").unwrap(),
            fields: firecraft_model::firestore::Map::new(),
            create_time: None,
            update_time: None,
        },
        &firecraft_model::firestore::DatabaseName::new("demo-project", "(default)").unwrap(),
    );
    let last = rig.unconfirmed(
        QUERY,
        &json!({"connection": id, "query": twelve, "page_size": 50, "loaded": 12,
                "after": cursor}),
    );
    assert_eq!(last.ok()["received"], 0);
    assert!(rig.firestore.data_sent().is_empty());
}

/// A run on several targets judges its total the same way, and shares the number confirmed out
/// among them: what one delivers or skips, or reads before it fails, is not left for the next.
#[test]
fn a_run_on_several_targets_is_judged_by_its_total() {
    covers!(C: "FS-009");
    let rig = rig();
    let id = rig.real();
    rig.threshold(10);
    let at = run_query_at(GOOGLE, "(default)", "");
    let run = |query: Value| {
        json!({"query": query, "page_size": 10,
               "targets": [{"connection": id}, {"connection": id}, {"connection": id}]})
    };
    // Three times what the query's limit leaves, or its offset too.
    rig.firestore.answer(&at, 200, &users(0, 3));
    let three = rig.unconfirmed(MANY, &run(users_query(&json!({"limit": 3}))));
    assert_eq!(three.ok()["documents"], 9);
    let skipping = users_query(&json!({"limit": 3, "offset": 4}));
    assert_eq!(
        asked(rig.unconfirmed(MANY, &run(skipping)).error()),
        asks(10, 21)
    );

    let all = run(users_query(&json!({})));
    assert_eq!(asked(rig.unconfirmed(MANY, &all).error()), asks(10, 30));
    rig.firestore.forget_sent();
    rig.firestore.answer(&at, 200, &users(0, 10));
    let ran = rig.confirming(MANY, &all, "30");
    assert_eq!(ran.ok()["documents"], 30);
    assert_eq!(rig.limits(), [json!(10), json!(10), json!(10)]);
    let ran = rig.confirming(MANY, &all, "10");
    assert_eq!(
        (&ran.ok()["read"], &ran.ok()["not_read"]),
        (&json!(1), &json!(2))
    );
    assert_eq!(rig.limits(), [json!(10)]);
    rig.confirming(MANY, &all, "14").ok();
    assert_eq!(rig.limits(), [json!(10), json!(4)]);

    // Four skipped and up to ten delivered for each: the second has two left.
    let skipped = format!(
        r#"[{{"skippedResults":4,"readTime":"2025-12-19T00:00:01Z"}},{}"#,
        users(0, 10).trim_start_matches('[')
    );
    rig.firestore.answer(&at, 200, &skipped);
    let ran = rig.confirming(MANY, &run(users_query(&json!({"offset": 4}))), "20");
    assert_eq!(rig.limits(), [json!(10), json!(2)]);
    assert_eq!(ran.ok()["not_read"], 1);
    assert_eq!(
        ran.ok()["targets"][1]["page"]["confirmed_items_reached"],
        true
    );

    // A document that arrived and was refused was read as well.
    let strange = answer(&[found("others/x", 1)]);
    rig.firestore.answer(&at, 200, &strange);
    let ran = rig.confirming(MANY, &all, "11");
    assert_eq!(ran.ok()["failed"], 3);
    assert_eq!(rig.limits(), [json!(10), json!(10), json!(9)]);
}

/// A run that reads several pages of a target is judged by all of them, reads them with the first
/// one's read time, and stops at the number that was confirmed (FS-012, PRD-015). A target can be
/// recorded on its own (FS-055).
#[test]
fn a_run_on_several_targets_reads_and_judges_every_page_that_is_asked_for() {
    covers!(C: "FS-012");
    let rig = rig();
    let id = rig.real();
    rig.threshold(30);
    let at = run_query_at(GOOGLE, "(default)", "");
    // As many pages as hold what was loaded, though one of them broke off in its middle.
    let run_for = |query: Value, documents: u64| {
        json!({"query": query, "page_size": 10, "targets": [
            {"connection": id, "documents": documents},
            {"connection": id, "recordHistory": true},
        ]})
    };
    let run = |query: Value| run_for(query, 23);
    let all = run(users_query(&json!({})));
    assert_eq!(asked(rig.unconfirmed(MANY, &all).error()), asks(30, 40));
    for (documents, items) in [(30, 40), (31, 50)] {
        let all = run_for(users_query(&json!({})), documents);
        assert_eq!(asked(rig.unconfirmed(MANY, &all).error()), asks(30, items));
    }
    // The limit of the query holds for the pages together.
    let short = run(users_query(&json!({"limit": 25})));
    assert_eq!(asked(rig.unconfirmed(MANY, &short).error()), asks(30, 35));
    rig.firestore.forget_sent();
    rig.firestore.answer(&at, 200, &users(0, 10));
    let ran = rig.confirming(MANY, &all, "40");
    assert_eq!(rig.limits(), [json!(10), json!(10), json!(10), json!(10)]);
    let targets = &ran.ok()["targets"];
    let page = &targets[0]["page"];
    assert_eq!(
        (&page["received"], &page["loaded"]),
        (&json!(30), &json!(30))
    );
    assert_eq!(targets[1]["page"]["loaded"], 10);
    assert_eq!(
        (&targets[0]["recorded"], &targets[1]["recorded"]),
        (&json!(false), &json!(true))
    );
    let ran = rig.confirming(MANY, &all, "34");
    assert_eq!(rig.limits(), [json!(10), json!(10), json!(10), json!(4)]);
    assert_eq!(
        ran.ok()["targets"][1]["page"]["confirmed_items_reached"],
        true
    );
    // Nobody confirms less than the threshold, and the targets after the bound are not read.
    let ran = rig.confirming(MANY, &all, "30");
    assert_eq!(rig.limits(), [json!(10), json!(10), json!(10)]);
    assert_eq!(ran.ok()["targets"][1]["not_read"], true);
}

/// A saved query is judged as the query it holds: on one target and on several, with its limit
/// and its offset, and confirmed with a number above the threshold.
#[test]
fn a_saved_query_is_judged_as_the_query_it_holds() {
    covers!(C: "FS-009");
    let rig = rig();
    let id = rig.real();
    rig.threshold(10);
    let at = run_query_at(GOOGLE, "(default)", "");
    let one = json!({"connection": id});
    let all = rig.save("all", "", &one, &users_query(&json!({})));
    let run = json!({"id": all, "page_size": 20});
    assert_eq!(asked(rig.unconfirmed(SAVED, &run).error()), asks(10, 20));
    rig.firestore.answer(&at, 200, &users(0, 15));
    let ran = rig.confirming(SAVED, &run, "15");
    assert_eq!(ran.ok()["page"]["received"], 15);
    assert_eq!(ran.ok()["page"]["confirmed_items_reached"], true);
    assert_eq!(rig.limits(), [json!(15)]);
    let next = json!({"id": all, "page_size": 20, "loaded": 15,
                      "after": ran.ok()["page"]["next"]});
    assert_eq!(
        asked(rig.confirming(SAVED, &next, "15").error()),
        asks(16, 35)
    );

    let few = rig.save("few", "", &one, &users_query(&json!({"limit": 5})));
    rig.firestore.answer(&at, 200, &users(0, 5));
    let ran = rig.unconfirmed(SAVED, &json!({"id": few, "page_size": 50}));
    assert_eq!(ran.ok()["page"]["received"], 5);
    let far = rig.save("far", "", &one, &users_query(&json!({"offset": 100})));
    assert_eq!(
        asked(
            rig.unconfirmed(SAVED, &json!({"id": far, "page_size": 10}))
                .error()
        ),
        asks(101, 110)
    );

    let two = json!({"databases": [
        {"connection": id, "database": "(default)"},
        {"connection": id, "database": "other"},
    ]});
    let both = rig.save("both", "", &two, &users_query(&json!({})));
    rig.firestore.forget_sent();
    let run = json!({"id": both, "page_size": 10});
    assert_eq!(asked(rig.unconfirmed(SAVED, &run).error()), asks(10, 20));
    assert!(rig.firestore.data_sent().is_empty());
    rig.firestore.answer(&at, 200, &users(0, 10));
    rig.firestore.recorded(
        &run_query_at(GOOGLE, "other", ""),
        &recorded::answer(FirestoreRequest::RunQuery, FirestoreAnswer::IndexMissing),
    );
    let ran = rig.confirming(SAVED, &run, "12");
    assert_eq!(ran.ok()["targets"]["documents"], 10);
    assert_eq!(rig.limits(), [json!(10), json!(2)]);
}

/// A change of the stored settings behind the engine's back.
type Change<'a> = &'a dyn Fn(&Source);

/// While what the user chose is not known (a record that cannot be read, one of a newer version, a
/// threshold that does not fit), the threshold is the lowest of its range: every page asks, and a
/// number still reads it (LOC-015).
#[test]
fn a_threshold_that_is_not_known_is_the_lowest() {
    covers!(C: "FS-009");
    let key = "safety.large_read_items";
    let unfit = |source: &Source| put_settings(source, &[(key, json!(5_000_000))]);
    let spoiled = |source: &Source| {
        put_settings(source, &[(key, json!(10))]);
        spoil_settings(source);
    };
    let newer = |source: &Source| put_newer_settings(source, &[(key, json!({"items": 10}))]);
    let ways: [(&str, Change<'_>); 3] =
        [("unfit", &unfit), ("spoiled", &spoiled), ("newer", &newer)];
    for (why, change) in ways {
        let source = new_source();
        let id = rig_with(&source).emulator();
        change(&source);
        let rig = rig_with(&source);
        rig.firestore
            .answer(&run_query_at(EMULATOR, "(default)", ""), 200, &users(0, 10));
        let at = place("GET", EMULATOR, &format!("{ROOT}/users"));
        rig.firestore.answer(&at, 200, &listed(10));
        let query = json!({"connection": id, "query": users_query(&json!({})), "page_size": 10});
        let list = json!({"connection": id, "collection": "users", "page_size": 10});
        let many = json!({"query": users_query(&json!({})), "page_size": 10,
                          "targets": [{"connection": id}]});
        for (command, params) in [(QUERY, &query), (LIST, &list), (MANY, &many)] {
            let refused = rig.unconfirmed(command, params);
            assert_eq!(asked(refused.error()), asks(1, 10), "{why} {command}");
            rig.confirming(command, params, "10").ok();
        }
    }
}

/// The documents of a listing or a get that had arrived when the user cancelled were read
/// (FS-140); a cancel before any arrived counts nothing.
#[test]
fn a_cancelled_listing_or_get_counts_what_had_arrived() {
    covers!(C: "FS-140");
    let page = listed(20);
    let begun = page.split_once("],").unwrap().0;
    let one = found("users/a", 1).replace(r#"{"document":"#, r#"[{"found":"#);
    let get = place("POST", GOOGLE, &format!("{ROOT}:batchGet"));
    let list = place("GET", GOOGLE, &format!("{ROOT}/users"));
    let listing = json!({"collection": "users"});
    let missing = json!({"collection": "users", "show_missing": true});
    let path = json!({"path": "users/a"});
    for (command, at, params, body, reads) in [
        (LIST, &list, &listing, begun, 20),
        (LIST, &list, &missing, begun, 20),
        (LIST, &list, &listing, r#"{"documents":[{"name":"#, 0),
        ("firestore.documents.get", &get, &path, one.as_str(), 1),
        ("firestore.documents.get", &get, &path, "[", 0),
    ] {
        let rig = rig();
        let mut params = params.clone();
        params["connection"] = json!(rig.real());
        rig.firestore.stall(at, body);
        let mut call = rig.invoker().invoke(command, &params);
        rig.spawner.run_until_stalled();
        assert!(!call.is_ended());
        call.cancel();
        rig.spawner.run_until_stalled();
        assert_eq!(
            block_on(call.outcome()).unwrap().unwrap_err().category(),
            Category::Cancelled
        );
        if reads == 0 {
            assert_eq!(rig.meter()["connections"], json!([]), "{body}");
        } else {
            assert_eq!(rig.reads()["exact"]["reads"], reads, "{command}");
            assert_eq!(rig.reads()["at_least"], true, "{command}");
        }
    }
}
