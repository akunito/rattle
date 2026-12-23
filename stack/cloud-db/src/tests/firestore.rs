// Copyright 2026 Open Rattle contributors
// SPDX-License-Identifier: Apache-2.0

//! Firestore.

use super::{serve_next, Got};
use crate::firestore::{Database, Document, Fields, Query, Range, Value};
use crate::{Error, When};
use client::Roots;
use google_storage::{Token, Tokens};
use std::net::TcpListener;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use std::time::Duration;

const ROOT: &str = "projects/p/databases/(default)/documents";
const TIME: &str = "2026-12-23T10:00:00.000001Z";

fn database(address: &str) -> Result<Database, Error> {
    let count = AtomicU32::new(0);
    let next = move || Ok((Token::new(&format!("token-{}", count.fetch_add(1, Ordering::Relaxed)))?, Duration::from_secs(3600)));
    Database::at(address, "p", "(default)", Arc::new(Tokens::new(next)), Arc::new(Roots::new()))
}

/// What `request` sends to a database that gives these answers, and what comes of it.
fn ask_all<T>(answers: &[(u16, &str)], request: impl FnOnce(&Database) -> Result<T, Error>) -> (Vec<Got>, Result<T, Error>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let database = database(&format!("http://{}", listener.local_addr().unwrap())).unwrap();
    std::thread::scope(|scope| {
        let served = scope.spawn(move || answers.iter().map(|(status, answer)| serve_next(&listener, *status, "", answer)).collect());
        let result = request(&database);
        (served.join().unwrap(), result)
    })
}

fn ask<T>(status: u16, answer: &str, request: impl FnOnce(&Database) -> Result<T, Error>) -> (Got, Result<T, Error>) {
    let (mut got, result) = ask_all(&[(status, answer)], request);
    (got.remove(0), result)
}

fn refusal(status: u16, word: &str) -> String {
    format!(r#"{{"error":{{"code":{status},"message":"Document already exists: secret","status":"{word}"}}}}"#)
}

/// Every type, and how the service writes it.
fn every() -> (Fields, String) {
    let list = [
        ("a", Value::Null, r#"{"nullValue":null}"#),
        ("b", Value::Bool(true), r#"{"booleanValue":true}"#),
        ("c", Value::Integer(i64::MIN), r#"{"integerValue":"-9223372036854775808"}"#),
        ("d", Value::Double(0.5), r#"{"doubleValue":0.5}"#),
        ("e", Value::Double(f64::INFINITY), r#"{"doubleValue":"Infinity"}"#),
        ("f", Value::Double(f64::NEG_INFINITY), r#"{"doubleValue":"-Infinity"}"#),
        ("g", Value::Time(TIME.to_string()), r#"{"timestampValue":"2026-12-23T10:00:00.000001Z"}"#),
        ("h", "é".into(), r#"{"stringValue":"é"}"#),
        ("i", Value::Bytes(vec![0, 255]), r#"{"bytesValue":"AP8="}"#),
        ("j", Value::Reference(format!("{ROOT}/users/x")), r#"{"referenceValue":"projects/p/databases/(default)/documents/users/x"}"#),
        ("k", Value::Place { latitude: 52.5, longitude: -13.5 }, r#"{"geoPointValue":{"latitude":52.5,"longitude":-13.5}}"#),
        ("l", Value::List(vec![1.into(), "x".into()]), r#"{"arrayValue":{"values":[{"integerValue":"1"},{"stringValue":"x"}]}}"#),
        ("m", Value::Map(Fields::from([("n".to_string(), 2.into())])), r#"{"mapValue":{"fields":{"n":{"integerValue":"2"}}}}"#),
    ];
    let text = list.iter().map(|(name, _, text)| format!(r#""{name}":{text}"#)).collect::<Vec<_>>().join(",");
    (list.into_iter().map(|(name, value, _)| (name.to_string(), value)).collect(), format!("{{{text}}}"))
}

fn found(name: &str, fields: &str) -> String {
    format!(r#"{{"name":"{ROOT}/{name}","fields":{fields},"createTime":"{TIME}","updateTime":"{TIME}"}}"#)
}

#[test]
fn a_document_is_read_by_its_path() {
    let (fields, text) = every();
    let answer = format!(r#"[{{"found":{},"readTime":"{TIME}"}}]"#, found("users/ada/letters/7", &text));
    let (got, document) = ask(200, &answer, |db| db.get(&["users", "ada", "letters", "7"]));
    assert_eq!(document, Ok(Some(Document { id: "7".to_string(), fields, version: TIME.to_string() })));
    assert_eq!(got.first, "POST /v1/projects/p/databases/(default)/documents:batchGet HTTP/1.1");
    assert_eq!(got.body, format!(r#"{{"documents":["{ROOT}/users/ada/letters/7"]}}"#));
    assert_eq!(got.field("authorization"), Some("Bearer token-0"));

    let none = format!(r#"[{{"missing":"{ROOT}/users/ada","readTime":"{TIME}"}}]"#);
    assert_eq!(ask(200, &none, |db| db.get(&["users", "ada"])).1, Ok(None));
    // What is empty is left out, and so is a 0 of a place.
    let empty = r#"{"l":{"arrayValue":{}},"m":{"mapValue":{}},"p":{"geoPointValue":{}},"n":{"doubleValue":"NaN"},"i":{"doubleValue":3}}"#;
    let document = ask(200, &format!(r#"[{{"found":{}}}]"#, found("users/ada", empty)), |db| db.get(&["users", "ada"])).1.unwrap().unwrap();
    assert_eq!((&document.fields["l"], &document.fields["m"]), (&Value::List(vec![]), &Value::Map(Fields::new())));
    assert_eq!((&document.fields["p"], &document.fields["i"]), (&Value::Place { latitude: 0.0, longitude: 0.0 }, &Value::Double(3.0)));
    assert!(matches!(document.fields["n"], Value::Double(n) if n.is_nan()));
}

#[test]
fn a_document_that_cannot_be_read_whole_is_an_error() {
    let get = |answer: &str| ask(200, answer, |db| db.get(&["users", "ada"])).1;
    for fields in [r#"{"a":{"newValue":1}}"#, r#"{"a":{"integerValue":1}}"#, r#"{"a":{"integerValue":"1.5"}}"#, r#"{"a":{}}"#,
        r#"{"a":{"doubleValue":"1"}}"#, r#"{"a":{"bytesValue":"?"}}"#, r#"{"a":{"arrayValue":{"values":[{"b":1}]}}}"#, "[]"]
    {
        assert_eq!(get(&format!(r#"[{{"found":{}}}]"#, found("users/ada", fields))), Err(Error::Unreadable), "{fields}");
    }
    // Another document than the one asked for, none at all, two, and no JSON.
    let other = format!(r#"[{{"found":{}}}]"#, found("users/eve", "{}"));
    let missing = format!(r#"[{{"missing":"{ROOT}/users/eve"}}]"#);
    let two = format!(r#"[{{"found":{0}}},{{"found":{0}}}]"#, found("users/ada", "{}"));
    for answer in [other.as_str(), &missing, &two, "[]", "{}", "[{}]", "x"] {
        assert_eq!(get(answer), Err(Error::Unreadable), "{answer}");
    }
}

#[test]
fn a_document_is_written_whole() {
    let (fields, text) = every();
    let done = format!(r#"{{"writeResults":[{{"updateTime":"{TIME}"}}],"commitTime":"{TIME}"}}"#);
    let (got, version) = ask(200, &done, |db| db.put(&["users", "ada"], &fields, When::Always));
    assert_eq!(version, Ok(TIME.to_string()));
    assert_eq!(got.first, "POST /v1/projects/p/databases/(default)/documents:commit HTTP/1.1");
    assert_eq!(got.body, format!(r#"{{"writes":[{{"update":{{"name":"{ROOT}/users/ada","fields":{text}}}}}]}}"#));
    let nan = Fields::from([("n".to_string(), Value::Double(f64::NAN))]);
    assert!(ask(200, &done, |db| db.put(&["u", "a"], &nan, When::Always)).0.body.contains(r#""n":{"doubleValue":"NaN"}"#));
    // A null would be a 0 there.
    let nowhere = Fields::from([("p".to_string(), Value::Place { latitude: f64::NAN, longitude: f64::NEG_INFINITY })]);
    let sent = ask(200, &done, |db| db.put(&["u", "a"], &nowhere, When::Always)).0.body;
    assert!(sent.contains(r#""p":{"geoPointValue":{"latitude":"NaN","longitude":"-Infinity"}}"#), "{sent}");

    let (got, deleted) = ask(200, r#"{"writeResults":[{}]}"#, |db| db.delete(&["users", "ada"], None));
    assert_eq!((deleted, got.body), (Ok(()), format!(r#"{{"writes":[{{"delete":"{ROOT}/users/ada"}}]}}"#)));
    // Nothing says that it was done.
    assert_eq!(ask(200, "{}", |db| db.delete(&["users", "ada"], None)).1, Err(Error::Unreadable));
}

#[test]
fn a_write_fails_when_the_document_changed_meanwhile() {
    let path = ["users", "ada"];
    let put = |status, word, when| ask(status, &refusal(status, word), |db| db.put(&path, &Fields::new(), when));
    let (got, result) = put(409, "ALREADY_EXISTS", When::Absent);
    assert_eq!(result, Err(Error::Changed));
    assert!(got.body.ends_with(r#""currentDocument":{"exists":false}}]}"#), "{}", got.body);
    for (status, word) in [(400, "FAILED_PRECONDITION"), (404, "NOT_FOUND")] {
        let (got, result) = put(status, word, When::Unchanged(TIME));
        assert_eq!(result, Err(Error::Changed));
        assert!(got.body.ends_with(&format!(r#""currentDocument":{{"updateTime":"{TIME}"}}}}]}}"#)), "{}", got.body);
        let (got, result) = ask(status, &refusal(status, word), |db| db.delete(&path, Some(TIME)));
        assert_eq!(result, Err(Error::Changed));
        assert!(got.body.ends_with(&format!(r#""currentDocument":{{"updateTime":"{TIME}"}}}}]}}"#)), "{}", got.body);
    }
    // Without a condition the same words mean something else.
    assert_eq!(put(400, "FAILED_PRECONDITION", When::Always).1, Err(Error::Service(400, "FAILED_PRECONDITION".to_string())));
    assert_eq!(put(404, "NOT_FOUND", When::Always).1, Err(Error::NoTable));
}

#[test]
fn a_query_reads_page_after_page() {
    let page = format!(r#"[{{"document":{},"readTime":"{TIME}"}},{{"readTime":"{TIME}"}}]"#, found("users/ada/letters/7", r#"{"n":{"integerValue":"5"}}"#));
    let letters = ["users", "ada", "letters"];
    let (got, all) = ask(200, &page, |db| db.query(&letters, &Query::all(2)));
    let all = all.unwrap();
    assert_eq!((all.len(), all[0].id.as_str(), &all[0].fields["n"]), (1, "7", &5.into()));
    assert_eq!(got.first, "POST /v1/projects/p/databases/(default)/documents/users/ada:runQuery HTTP/1.1");
    assert_eq!(got.body, concat!(
        r#"{"structuredQuery":{"from":[{"collectionId":"letters"}],"#,
        r#""orderBy":[{"field":{"fieldPath":"__name__"},"direction":"ASCENDING"}],"limit":2}}"#
    ));

    let (yes, null, nan) = (Value::Bool(true), Value::Null, Value::Double(f64::NAN));
    let equal = [("read", &yes), ("a.b", &null), ("c", &nan)];
    let query = Query { equal: &equal, by: Some(("n", Range::All)), descending: true, limit: 2, after: Some(&all[0]) };
    let (got, none) = ask(200, &format!(r#"[{{"readTime":"{TIME}"}}]"#), |db| db.query(&letters, &query));
    assert_eq!(none, Ok(vec![]));
    assert_eq!(got.body, concat!(
        r#"{"structuredQuery":{"from":[{"collectionId":"letters"}],"where":{"compositeFilter":{"op":"AND","filters":["#,
        r#"{"fieldFilter":{"field":{"fieldPath":"read"},"op":"EQUAL","value":{"booleanValue":true}}},"#,
        r#"{"unaryFilter":{"field":{"fieldPath":"`a.b`"},"op":"IS_NULL"}},"#,
        r#"{"unaryFilter":{"field":{"fieldPath":"c"},"op":"IS_NAN"}}]}},"#,
        r#""orderBy":[{"field":{"fieldPath":"n"},"direction":"DESCENDING"},{"field":{"fieldPath":"__name__"},"direction":"DESCENDING"}],"#,
        r#""startAt":{"values":[{"integerValue":"5"},{"referenceValue":"projects/p/databases/(default)/documents/users/ada/letters/7"}],"#,
        r#""before":false},"limit":2}}"#
    ));
    // Where to go on is not known without the field that orders.
    let query = Query { by: Some(("x", Range::All)), ..query };
    assert!(matches!(database("http://127.0.0.1:1").unwrap().query(&letters, &query), Err(Error::BadName(_))));
}

#[test]
fn a_query_reads_a_part_of_the_values() {
    let (a, b) = (1.into(), 2.into());
    let one = |op: &str, n| format!(r#"{{"fieldFilter":{{"field":{{"fieldPath":"n"}},"op":"{op}","value":{{"integerValue":"{n}"}}}}}}"#);
    for (range, filters) in [
        (Range::Below(&a), one("LESS_THAN", 1)),
        (Range::AtMost(&a), one("LESS_THAN_OR_EQUAL", 1)),
        (Range::Above(&a), one("GREATER_THAN", 1)),
        (Range::AtLeast(&a), one("GREATER_THAN_OR_EQUAL", 1)),
        (Range::Between(&a, &b), format!("{},{}", one("GREATER_THAN_OR_EQUAL", 1), one("LESS_THAN_OR_EQUAL", 2))),
    ] {
        let query = Query { by: Some(("n", range)), ..Query::all(9) };
        let (got, _) = ask(200, "[]", |db| db.query(&["c"], &query));
        assert!(got.body.contains(&format!(r#""filters":[{filters}]"#)), "{}", got.body);
    }
}

#[test]
fn a_query_that_breaks_off_is_an_error() {
    let first = found("c/1", "{}");
    let query = |answer: &str| ask(200, answer, |db| db.query(&["c"], &Query::all(9))).1;
    let broken = format!(r#"[{{"document":{first}}},{}]"#, refusal(429, "RESOURCE_EXHAUSTED"));
    assert_eq!(query(&broken), Err(Error::Busy));
    // A part that says nothing, and documents of other collections.
    for part in ["{}".to_string(), format!(r#"{{"document":{}}}"#, found("d/1", "{}")), format!(r#"{{"document":{}}}"#, found("c/1/d/2", "{}"))] {
        assert_eq!(query(&format!(r#"[{{"document":{first}}},{part}]"#)), Err(Error::Unreadable), "{part}");
    }
}

#[test]
fn no_name_leads_to_another_place() {
    let db = database("http://127.0.0.1:1").unwrap();
    let long = "x".repeat(1501);
    for name in ["", "a/b", ".", "..", "__id1__", &long] {
        for path in [[name, "x"], ["x", name]] {
            assert!(matches!(db.get(&path), Err(Error::BadName(_))), "{name}");
            assert!(matches!(db.put(&path, &Fields::new(), When::Always), Err(Error::BadName(_))), "{name}");
            assert!(matches!(db.delete(&path, None), Err(Error::BadName(_))), "{name}");
        }
        assert!(matches!(db.query(&["x", "y", name], &Query::all(1)), Err(Error::BadName(_))), "{name}");
        assert!(matches!(db.query(&[name, "y", "z"], &Query::all(1)), Err(Error::BadName(_))), "{name}");
    }
    // A collection is no document, and the other way round.
    assert!(matches!((db.get(&["users"]), db.get(&[])), (Err(Error::BadName(_)), Err(Error::BadName(_)))));
    assert!(matches!((db.query(&["users", "ada"], &Query::all(1)), db.query(&[], &Query::all(1))), (Err(Error::BadName(_)), Err(Error::BadName(_)))));

    // In a URL a name is written so that it stays one, and a field in quotes too.
    let (got, _) = ask(200, "[]", |db| db.query(&["a b", "c?d#e:f", "g"], &Query::all(1)));
    assert_eq!(got.first, "POST /v1/projects/p/databases/(default)/documents/a%20b/c%3Fd%23e%3Af:runQuery HTTP/1.1");
    let one = 1.into();
    for (name, written) in [("a`b\\", r#""fieldPath":"`a\\`b\\\\`""#), ("1a", r#""fieldPath":"`1a`""#), ("_a1", r#""fieldPath":"_a1""#)] {
        let (got, _) = ask(200, "[]", |db| db.query(&["c"], &Query { equal: &[(name, &one)], ..Query::all(1) }));
        assert!(got.body.contains(written), "{}", got.body);
    }
    for name in ["", "__name__", &long] {
        assert!(matches!(db.query(&["c"], &Query { equal: &[(name, &one)], ..Query::all(1) }), Err(Error::BadName(_))), "{name}");
    }
}

#[test]
fn a_refused_token_is_replaced_once() {
    let none = format!(r#"[{{"missing":"{ROOT}/c/1"}}]"#);
    let refused = refusal(401, "UNAUTHENTICATED");
    let (got, result) = ask_all(&[(401, &refused), (200, &none)], |db| db.get(&["c", "1"]));
    assert_eq!(result, Ok(None));
    assert_eq!((got[0].field("authorization"), got[1].field("authorization")), (Some("Bearer token-0"), Some("Bearer token-1")));
    assert_eq!(ask_all(&[(401, &refused), (401, &refused)], |db| db.get(&["c", "1"])).1, Err(Error::Forbidden));
}

#[test]
fn a_refusal_says_why_and_nothing_of_a_document() {
    let get = |status, answer: &str| ask(status, answer, |db| db.get(&["c", "1"])).1.unwrap_err();
    assert_eq!(get(429, &refusal(429, "RESOURCE_EXHAUSTED")), Error::Busy);
    assert_eq!(get(409, &refusal(409, "ABORTED")), Error::Busy);
    assert_eq!(get(403, &refusal(403, "PERMISSION_DENIED")), Error::Forbidden);
    // The service puts the refusal of a request with an answer in parts into a list.
    assert_eq!(get(404, &format!("[{}]", refusal(404, "NOT_FOUND"))), Error::NoTable);
    assert_eq!(get(500, &refusal(500, "INTERNAL")), Error::Service(500, "INTERNAL".to_string()));
    assert_eq!(get(500, &refusal(500, "a secret")), Error::Service(500, String::new()));
    assert_eq!(get(502, "<html>"), Error::Service(502, String::new()));
}

#[test]
fn a_token_goes_over_https_only() {
    let at = |address: &str| database(address).map(|_| ());
    assert_eq!((at("https://firestore.example"), at("http://127.0.0.1:8080/")), (Ok(()), Ok(())));
    assert_eq!(at("http://10.0.0.1"), Err(Error::BadName("another machine is reached over https only")));
    assert!(matches!((at("https://x.example/a"), at("x")), (Err(Error::BadName(_)), Err(Error::BadName(_)))));
    let new = |project: &str, name: &str| {
        let tokens = Tokens::new(|| Err(google_storage::Error::NoToken("no key".to_string())));
        Database::new(project, name, Arc::new(tokens), Arc::new(Roots::new()))
    };
    for (project, name) in [("", "d"), ("p", ""), ("p/q", "d"), ("p", ".."), ("p", "a?b")] {
        assert!(matches!(new(project, name), Err(Error::BadName(_))), "{project} {name}");
    }
    let db = new("p", "(default)").unwrap();
    assert!(matches!(db.get(&["c", "1"]), Err(Error::NoToken(why)) if why.contains("no key")));
}
