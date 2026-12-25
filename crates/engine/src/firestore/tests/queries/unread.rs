//! Documents that this version cannot read, among those of a query (SEC-061): the others are
//! delivered, these are counted, and paging leaves none out and repeats none.

#![allow(
    clippy::arithmetic_side_effects,
    reason = "test code; the numbers of a few documents"
)]

use super::*;

/// `users/u{n}` with the field `n` readable, and beside it a value that no version knows.
fn odd(n: i64) -> String {
    odd_with(n, &format!(r#"{{"integerValue":"{n}"}}"#))
}

/// The same with `order` as its field `n`.
fn odd_with(n: i64, order: &str) -> String {
    format!(
        r#"{{"document":{{"name":"projects/demo-project/databases/(default)/documents/users/u{n:02}","fields":{{"n":{order},"x":{{"laterValue":"secret"}},"y":{{"stringValue":"secret too"}}}}}},"readTime":"{T}"}}"#
    )
}

/// The documents `from..to` of a collection in which those of `strange` cannot be read.
fn some(from: i64, to: i64, strange: &[i64]) -> Vec<String> {
    (from..to)
        .map(|n| {
            if strange.contains(&n) {
                odd(n)
            } else {
                found(&format!("users/u{n:02}"), n)
            }
        })
        .collect()
}

/// What was delivered, in its order: the ID of a document, or `-` for one that cannot be read.
fn told(streamed: &Streamed) -> Vec<String> {
    let one = |part: &Value| match part.get("unread") {
        Some(count) => {
            // Nothing is told of it but that it is there.
            assert_eq!(*part, json!({"unread": 1}), "{count}");
            "-".to_owned()
        }
        None => part["document"]["path"].as_str().unwrap().to_owned(),
    };
    streamed.partials.iter().map(one).collect()
}

#[test]
fn paging_loses_and_repeats_nothing_around_a_document_that_cannot_be_read() {
    covers!(C: "SEC-061", "FS-009", "FS-044", "FS-140");
    const ALL: i64 = 25;
    // The first, one in the middle, the last of a page, the first of the next, the last of all, and
    // a whole page of them.
    let whole_page: Vec<i64> = (10..20).collect();
    let cases: [&[i64]; 7] = [&[0], &[4], &[9], &[10], &[24], &[9, 10, 19], &whole_page];
    for strange in cases {
        let rig = rig();
        let id = rig.real();
        let at = run_query_at(GOOGLE, "(default)", "");
        let mut seen = Vec::new();
        let (mut unread, mut reads) = (0, 0);
        let mut given = json!({});
        for from in [0, 10, 20] {
            let to = ALL.min(from + 10);
            rig.firestore
                .answer(&at, 200, &answer(&some(from, to, strange)));
            let mut params = given.clone();
            params["connection"] = json!(id);
            params["query"] = users_query(&json!({}));
            params["page_size"] = json!(10);
            let streamed = rig.query(&params);
            let page = streamed.ok();
            assert_eq!(page["received"], to - from, "{strange:?}");
            assert_eq!(page["loaded"], to, "{strange:?}");
            assert_eq!(page["more_may_follow"], to < ALL, "{strange:?}");
            assert_eq!(page["error"], Value::Null, "{strange:?}");
            seen.extend(told(&streamed));
            unread += page["unread"].as_i64().unwrap();
            reads += page["reads"].as_i64().unwrap();
            if from > 0 {
                // It began after the last one that arrived, whether it could be read or not.
                let sent = rig.bodies(&at).pop().unwrap();
                let last = from - 1;
                assert_eq!(
                    sent["structuredQuery"]["startAt"],
                    json!({"values": [
                        {"integerValue": last.to_string()},
                        {"referenceValue": format!(
                            "projects/demo-project/databases/(default)/documents/users/u{last:02}")},
                    ], "before": false}),
                    "{strange:?}"
                );
            }
            let next = page["next"].as_str().unwrap_or_default();
            assert!(!next.contains("secret"), "{next}");
            given = json!({"loaded": page["loaded"], "after": page["next"],
                "read_time": page["first_read_time"]});
        }
        let expected: Vec<String> = (0..ALL)
            .map(|n| {
                if strange.contains(&n) {
                    "-".to_owned()
                } else {
                    format!("users/u{n:02}")
                }
            })
            .collect();
        assert_eq!(seen, expected);
        assert_eq!(usize::try_from(unread).unwrap(), strange.len());
        assert_eq!(reads, ALL);
        assert_eq!(
            paths_metered(&rig),
            json!([{"path": "users", "other_paths": false, "collection_group": false,
                    "figures": at_least(25)}])
        );
    }
}

/// The same whatever the order is: falling, of several fields, or of a field inside a map, whose
/// neighbours there are no part of the cursor.
#[test]
fn paging_goes_on_after_a_document_that_cannot_be_read_in_every_order() {
    covers!(C: "SEC-061", "FS-044");
    const ALL: i64 = 30;
    let order = |field: &str, direction: &str| json!({"field": {"fieldPath": field}, "direction": direction});
    let whole = |n: i64| json!({"integerValue": n.to_string()});
    // `at` is the place of a document in the order that was asked for.
    type Values = fn(i64) -> (i64, i64);
    let cases: [(Value, Values, &[&str]); 4] = [
        (json!([order("n", "DESCENDING")]), |at| (0, 40 - at), &["n"]),
        (
            json!([order("g", "ASCENDING"), order("n", "DESCENDING")]),
            |at| (at / 4, 40 - at),
            &["g", "n"],
        ),
        (
            json!([order("m.a", "DESCENDING"), order("n", "ASCENDING")]),
            |at| (-(at / 2), at),
            &["m.a", "n"],
        ),
        (json!([order("m.a", "ASCENDING")]), |at| (at, 0), &["m.a"]),
    ];
    for (orders, values, named) in cases {
        for strange in [&[5][..], &[9], &[10], &[18, 19, 20], &[]] {
            let rig = rig();
            let id = rig.real();
            let at = run_query_at(GOOGLE, "(default)", "");
            let message = |place: i64| {
                let (first, n) = values(place);
                let mut fields = json!({
                    "g": whole(first), "n": whole(n), "beside": {"stringValue": "secret"},
                    "m": {"mapValue": {"fields": {
                        "a": whole(first), "private": {"stringValue": "secret"}}}},
                });
                if strange.contains(&place) {
                    fields["x"] = json!({"laterValue": "secret"});
                }
                let name = format!(
                    "projects/demo-project/databases/(default)/documents/users/u{place:02}"
                );
                json!({"document": {"name": name, "fields": fields, "createTime": T,
                    "updateTime": T}, "readTime": T})
                .to_string()
            };
            let query = users_query(&json!({"orderBy": orders}));
            let mut given = json!({});
            let mut seen = Vec::new();
            for from in [0, 10, 20] {
                let page: Vec<String> = (from..from + 10).map(message).collect();
                rig.firestore.answer(&at, 200, &answer(&page));
                let mut params = given.clone();
                params["connection"] = json!(id);
                params["query"] = query.clone();
                params["page_size"] = json!(10);
                let streamed = rig.query(&params);
                seen.extend(told(&streamed));
                if from > 0 {
                    let (first, n) = values(from - 1);
                    let mut start: Vec<Value> = named
                        .iter()
                        .map(|field| whole(if *field == "n" { n } else { first }))
                        .collect();
                    start.push(json!({"referenceValue": format!(
                        "projects/demo-project/databases/(default)/documents/users/u{:02}", from - 1)}));
                    let sent = rig.bodies(&at).pop().unwrap();
                    assert_eq!(
                        sent["structuredQuery"]["startAt"],
                        json!({"values": start, "before": false}),
                        "{named:?} {strange:?}"
                    );
                }
                let page = streamed.ok();
                if from == 20 {
                    // A full page may be the last one, whose cursor leads on as any other's.
                    assert_eq!(page["loaded"], ALL);
                }
                // The name and the values of the order, and nothing that is beside them.
                let next: Value = serde_json::from_str(page["next"].as_str().unwrap()).unwrap();
                let (first, n) = values(from + 9);
                let mut fields = json!({});
                for field in named {
                    match *field {
                        "m.a" => {
                            fields["m"] = json!({"mapValue": {"fields": {"a": whole(first)}}});
                        }
                        "n" => fields["n"] = whole(n),
                        field => fields[field] = whole(first),
                    }
                }
                assert_eq!(
                    next,
                    json!({"name": format!(
                        "projects/demo-project/databases/(default)/documents/users/u{:02}", from + 9),
                        "fields": fields}),
                    "{named:?} {strange:?}"
                );
                given = json!({"loaded": page["loaded"], "after": page["next"],
                    "read_time": page["first_read_time"]});
            }
            let expected: Vec<String> = (0..ALL)
                .map(|place| {
                    if strange.contains(&place) {
                        "-".to_owned()
                    } else {
                        format!("users/u{place:02}")
                    }
                })
                .collect();
            assert_eq!(seen, expected);
        }
    }
}

/// Where the next page would begin after a value that cannot be read, nothing is guessed: the page
/// is given, there is no next one, and the result says so. Elsewhere in the page the same document
/// stops nothing.
#[test]
fn a_page_that_ends_with_an_order_value_that_cannot_be_read_leads_no_further_and_says_why() {
    covers!(C: "SEC-061", "FS-044", "FS-009");
    let rig = rig();
    let id = rig.real();
    let at = run_query_at(GOOGLE, "(default)", "");
    let query = |params: Value| {
        let mut all = params;
        all["connection"] = json!(id);
        all["page_size"] = json!(10);
        rig.query(&all)
    };
    let strange = [
        r#"{"laterValue":"secret"}"#,
        r#"{"integerValue":"9","later":"secret"}"#,
        r#"{"integerValue":"secret"}"#,
    ];
    for order in strange {
        let mut page = users(0, 9);
        page.push(odd_with(9, order));
        rig.firestore.answer(&at, 200, &answer(&page));
        let ended = query(json!({"query": users_query(&json!({}))}));
        assert_eq!(told(&ended).len(), 10);
        let page = ended.ok();
        assert_eq!(
            (&page["received"], &page["unread"]),
            (&json!(10), &json!(1))
        );
        assert_eq!(page["more_may_follow"], true);
        assert_eq!(page["next"], Value::Null);
        assert_eq!(page["error"]["code"], "firestore.next_page_unknown");
        assert_eq!(page["error"]["category"], "unsupported");
        assert!(!page.to_string().contains("secret"), "{page}");
        assert!(!page.to_string().contains("u09"), "{page}");
    }
    // The last page has no next one to look for.
    rig.firestore
        .answer(&at, 200, &answer(&[odd_with(0, strange[0])]));
    let last = query(json!({"query": users_query(&json!({}))}));
    assert_eq!(last.ok()["error"], Value::Null);
    assert_eq!(last.ok()["more_may_follow"], false);
    // Not the last of its page.
    let mut page = vec![odd_with(0, strange[0])];
    page.extend(users(1, 9));
    rig.firestore.answer(&at, 200, &answer(&page));
    let led_on = query(json!({"query": users_query(&json!({}))}));
    assert_eq!(led_on.ok()["error"], Value::Null);
    assert!(led_on.ok()["next"].as_str().unwrap().contains("u09"));
    // Ordered by its name alone, every document can be started after.
    let mut page = users(0, 9);
    page.push(odd_with(9, strange[0]));
    rig.firestore.answer(&at, 200, &answer(&page));
    let named = query(json!({"query": users_query(&json!({"orderBy": []}))}));
    assert_eq!(named.ok()["error"], Value::Null);
    let next = named.ok()["next"].as_str().unwrap();
    assert!(next.contains("u09") && !next.contains("secret"), "{next}");
}

/// The query's own limit counts what arrived: a document that cannot be read takes its place.
#[test]
fn a_document_that_cannot_be_read_counts_toward_the_limit_of_the_query() {
    covers!(C: "SEC-061", "FS-009");
    let rig = rig();
    let id = rig.real();
    let at = run_query_at(GOOGLE, "(default)", "");
    let query = users_query(&json!({"limit": 12}));
    rig.firestore
        .answer(&at, 200, &answer(&some(0, 10, &[3, 9])));
    let first = rig.query(&json!({"connection": id, "query": query, "page_size": 10}));
    let page = first.ok();
    rig.firestore
        .answer(&at, 200, &answer(&some(10, 12, &[11])));
    let second = rig.query(&json!({"connection": id, "query": query, "page_size": 10,
        "loaded": page["loaded"], "after": page["next"]}));
    assert_eq!(rig.bodies(&at)[1]["structuredQuery"]["limit"], 2);
    assert_eq!(second.ok()["loaded"], 12);
    assert_eq!(second.ok()["unread"], 1);
    assert_eq!(second.ok()["more_may_follow"], false);
    assert_eq!(second.ok()["next"], Value::Null);
}

/// FS-140: what was received before a cancel is counted, the documents that cannot be read too.
#[test]
fn a_query_cut_short_counts_the_documents_that_cannot_be_read() {
    covers!(C: "SEC-061", "FS-140");
    let rig = rig();
    let id = rig.real();
    let at = run_query_at(GOOGLE, "(default)", "");
    let begun = format!("[{},{},{{\"docu", users(0, 1)[0], odd(1));
    rig.firestore.stall(&at, &begun);
    let params = json!({"connection": id, "query": users_query(&json!({})), "page_size": 10});
    let mut running = rig.invoker().invoke("firestore.documents.query", &params);
    rig.spawner.run_until_stalled();
    let mut parts = Vec::new();
    while let Some(event) = running.try_next() {
        if let Event::PartialResult(part) = event {
            parts.push(part);
        }
    }
    // It is told as it arrives, not at the end of a page that may never come.
    assert_eq!(parts.len(), 2);
    assert_eq!(parts[1], json!({"unread": 1}));
    running.cancel();
    rig.spawner.run_until_stalled();
    assert_eq!(
        paths_metered(&rig),
        json!([{"path": "users", "other_paths": false, "collection_group": false,
                "figures": at_least(2)}])
    );
}

/// A run on several targets names the target of each, and counts them in all.
#[test]
fn a_run_on_several_targets_counts_the_documents_that_cannot_be_read() {
    covers!(C: "SEC-061", "FS-211");
    let rig = rig();
    let id = rig.real();
    let at = run_query_at(GOOGLE, "(default)", "");
    rig.firestore
        .answer(&at, 200, &answer(&some(0, 4, &[1, 2])));
    let target = json!({"connection": id});
    let run = rig.stream(
        "firestore.queries.run_many",
        &json!({"query": users_query(&json!({})), "targets": [target, target]}),
        Options::default(),
    );
    let output = run.ok();
    assert_eq!(
        (&output["documents"], &output["unread"]),
        (&json!(4), &json!(4))
    );
    assert_eq!(output["targets"][1]["page"]["unread"], 2);
    let of = |target: i64| {
        let part = json!({"target": target, "unread": 1});
        run.partials.iter().filter(|it| **it == part).count()
    };
    assert_eq!((of(0), of(1)), (2, 2));
}

/// SEC-091: the cursor holds a name and values, and the result's `Debug` form shows none of it.
#[test]
fn the_debug_form_of_a_page_shows_no_cursor() {
    covers!("SEC-091");
    let page = crate::commands::firestore_queries::PageOutput {
        pages: 1,
        received: 1,
        unread: 1,
        loaded: 1,
        more_may_follow: true,
        next: Some("secret".to_owned()),
        first_read_time: None,
        read_time: None,
        spans_two_times: false,
        projected: false,
        skipped: 0,
        reads: 1,
        reads_at_least: false,
        confirmed_items_reached: false,
        warnings: Vec::new(),
        warnings_more: 0,
        error: None,
    };
    let shown = format!("{page:?}");
    assert!(!shown.contains("secret"), "{shown}");
    assert!(shown.contains("unread: 1"), "{shown}");
}
