// Copyright 2026 Open Rattle contributors
// SPDX-License-Identifier: Apache-2.0

//! Cosmos DB.

use super::{serve_next, Got};
use crate::cosmos::{sign, version, Container, Page, Query};
use crate::{Error, When};
use aws::base64;
use client::Roots;
use json::Value;
use std::net::TcpListener;
use std::sync::Arc;

/// The key of the example in the service's documentation. It opens nothing.
const KEY: &str = "dsZQi3KtZmCv1ljt3VNWNm7sQUF1y5rJfC6kv5JiwvW0EndXdDku/dkKBp8/ufDToSxLzR4y+O/0H/t4bQtVNw=="; // not-a-secret

const ITEM: &str = r#"{"id":"ada","city":"London","n":1.5,"_etag":"\"00-1\"","_ts":1}"#;

fn container(address: &str) -> Result<Container, Error> {
    Container::at(address, "D", "C 1", KEY, Arc::new(Roots::new()))
}

/// What `request` sends to a container that gives these answers (status, more fields, body), and what comes of it.
fn ask_all<T>(answers: &[(u16, &str, &str)], request: impl FnOnce(&Container) -> T) -> (Vec<Got>, T) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let container = container(&format!("http://{}", listener.local_addr().unwrap())).unwrap();
    std::thread::scope(|scope| {
        let served = scope.spawn(move || answers.iter().map(|(status, fields, answer)| serve_next(&listener, *status, fields, answer)).collect());
        let result = request(&container);
        (served.join().unwrap(), result)
    })
}

fn ask<T>(status: u16, answer: &str, request: impl FnOnce(&Container) -> T) -> (Got, T) {
    let (mut got, result) = ask_all(&[(status, "", answer)], request);
    (got.remove(0), result)
}

fn london() -> [Value; 1] {
    [text("London")]
}

fn text(text: &str) -> Value {
    Value::String(text.to_string())
}

fn item() -> Value {
    json::decode(ITEM).unwrap()
}

#[test]
fn a_request_is_signed_as_documented() {
    let key = base64::decode(KEY).unwrap();
    // The example of the page on access control, but for the capital letters after a percent sign.
    assert_eq!(
        sign(&key, "GET", "dbs", "dbs/ToDoList", "Thu, 27 Apr 2017 00:51:12 GMT"),
        "type%3Dmaster%26ver%3D1.0%26sig%3Dc09PEVJrgp2uQRkr934kFbTqhByc7TVr3OHyqlu%2Bc%2Bc%3D"
    );
    // The link of an item for one, that of the container for all.
    let (got, _) = ask(200, ITEM, |c| c.get(&london(), "ada"));
    let date = got.field("x-ms-date").unwrap();
    assert_eq!(got.field("authorization"), Some(sign(&key, "GET", "docs", "dbs/D/colls/C 1/docs/ada", date).as_str()));
    let (got, _) = ask(201, ITEM, |c| c.put(&london(), &item(), When::Absent));
    let date = got.field("x-ms-date").unwrap();
    assert_eq!(got.field("authorization"), Some(sign(&key, "POST", "docs", "dbs/D/colls/C 1", date).as_str()));
}

#[test]
fn an_item_is_read_by_its_id() {
    let (got, read) = ask(200, ITEM, |c| c.get(&london(), "ada"));
    let read = read.unwrap().unwrap();
    assert_eq!((&read, version(&read)), (&item(), Some("\"00-1\"")));
    assert_eq!(got.first, "GET /dbs/D/colls/C%201/docs/ada HTTP/1.1");
    assert_eq!((got.field("x-ms-version"), got.field("x-ms-documentdb-partitionkey")), (Some("2018-12-31"), Some(r#"["London"]"#)));
    assert_eq!(ask(404, r#"{"code":"NotFound"}"#, |c| c.get(&london(), "ada")).1, Ok(None));
    // Another item, one without a version, and no JSON.
    for answer in [r#"{"id":"eve","_etag":"1"}"#, r#"{"id":"ada"}"#, "x"] {
        assert_eq!(ask(200, answer, |c| c.get(&london(), "ada")).1, Err(Error::Unreadable), "{answer}");
    }
}

#[test]
fn a_partition_key_is_sent_in_ascii() {
    let sent = |values: &[Value]| ask(200, ITEM, |c| c.get(values, "ada")).0.field("x-ms-documentdb-partitionkey").map(str::to_string);
    assert_eq!(sent(&[text("Köln 😀\r\n\u{7f}\"")]).as_deref(), Some(r#"["K\u00f6ln \ud83d\ude00\r\n\u007f\""]"#));
    assert_eq!(sent(&[text("a"), Value::Number(2.0), Value::Bool(true), Value::Null]).as_deref(), Some(r#"["a",2,true,null]"#));
    let c = container("http://127.0.0.1:1").unwrap();
    for bad in [&[][..], &[Value::Array(vec![])], &[Value::Object(vec![])]] {
        assert!(matches!(c.get(bad, "ada"), Err(Error::BadName(_))));
    }
}

#[test]
fn an_item_is_written_whole() {
    let (got, put) = ask(200, ITEM, |c| c.put(&london(), &item(), When::Always));
    assert_eq!(put, Ok("\"00-1\"".to_string()));
    assert_eq!((got.first.as_str(), got.body.as_str()), ("POST /dbs/D/colls/C%201/docs HTTP/1.1", ITEM));
    assert_eq!((got.field("x-ms-documentdb-is-upsert"), got.field("content-type")), (Some("true"), Some("application/json")));
    let (got, deleted) = ask(204, "", |c| c.delete(&london(), "ada", None));
    assert_eq!((deleted, got.first.as_str()), (Ok(()), "DELETE /dbs/D/colls/C%201/docs/ada HTTP/1.1"));
    assert_eq!(ask(404, "", |c| c.delete(&london(), "ada", None)).1, Ok(()));
    let c = container("http://127.0.0.1:1").unwrap();
    assert!(matches!(c.put(&london(), &Value::Object(vec![]), When::Always), Err(Error::BadName(_))));
}

#[test]
fn a_number_that_json_cannot_hold_is_refused() {
    let c = container("http://127.0.0.1:1").unwrap();
    let named = |value: Value| Value::Object(vec![("id".to_string(), text("ada")), ("n".to_string(), value)]);
    for number in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        for item in [named(Value::Number(number)), named(Value::Array(vec![named(Value::Number(number))]))] {
            assert!(matches!(c.put(&london(), &item, When::Always), Err(Error::BadName(_))), "{number}");
        }
        assert!(matches!(c.get(&[Value::Number(number)], "ada"), Err(Error::BadName(_))), "{number}");
        let query = Query { partition: &london(), sql: "SELECT * FROM c WHERE c.n = @n", parameters: &[("@n", &Value::Number(number))], limit: 2, after: None };
        assert!(matches!(c.query(&query), Err(Error::BadName(_))), "{number}");
    }
}

#[test]
fn a_write_fails_when_the_item_changed_meanwhile() {
    let (got, put) = ask(409, r#"{"code":"Conflict"}"#, |c| c.put(&london(), &item(), When::Absent));
    assert_eq!((put, got.field("x-ms-documentdb-is-upsert")), (Err(Error::Changed), None));
    assert_eq!(got.first, "POST /dbs/D/colls/C%201/docs HTTP/1.1");
    let seen = "\"00-1\"";
    for status in [412, 404] {
        let (got, put) = ask(status, "", |c| c.put(&london(), &item(), When::Unchanged(seen)));
        assert_eq!((put, got.field("if-match")), (Err(Error::Changed), Some(seen)));
        assert_eq!(got.first, "PUT /dbs/D/colls/C%201/docs/ada HTTP/1.1");
        let (got, deleted) = ask(status, "", |c| c.delete(&london(), "ada", Some(seen)));
        assert_eq!((deleted, got.field("if-match")), (Err(Error::Changed), Some(seen)));
    }
}

#[test]
fn a_query_reads_page_after_page() {
    let city = text("x' OR true --");
    let query = Query { partition: &london(), sql: "SELECT * FROM c WHERE c.city = @city", parameters: &[("@city", &city)], limit: 2, after: None };
    let first = format!(r#"{{"_rid":"r","Documents":[{ITEM}],"_count":1}}"#);
    let (got, page) = ask_all(&[(200, "x-ms-continuation: {\"token\":\"+1\"}\r\n", &first)], |c| c.query(&query));
    let page = page.unwrap();
    assert_eq!(page, Page { items: vec![item()], next: Some(r#"{"token":"+1"}"#.to_string()) });
    let got = &got[0];
    assert_eq!(got.first, "POST /dbs/D/colls/C%201/docs HTTP/1.1");
    // A value of the caller is never a part of the query.
    assert_eq!(got.body, r#"{"query":"SELECT * FROM c WHERE c.city = @city","parameters":[{"name":"@city","value":"x' OR true --"}]}"#);
    assert_eq!((got.field("content-type"), got.field("x-ms-documentdb-isquery")), (Some("application/query+json"), Some("True")));
    assert_eq!((got.field("x-ms-max-item-count"), got.field("x-ms-continuation")), (Some("2"), None));

    let (got, last) = ask(200, r#"{"Documents":[]}"#, |c| c.query(&Query { after: page.next.as_deref(), ..query }));
    assert_eq!((last, got.field("x-ms-continuation")), (Ok(Page { items: vec![], next: None }), page.next.as_deref()));
    for answer in ["{}", "[]", r#"{"Documents":1}"#] {
        assert_eq!(ask(200, answer, |c| c.query(&query)).1, Err(Error::Unreadable));
    }
    let c = container("http://127.0.0.1:1").unwrap();
    for name in ["city", "@", "@a b"] {
        assert!(matches!(c.query(&Query { parameters: &[(name, &city)], ..query }), Err(Error::BadName(_))), "{name}");
    }
}

#[test]
fn a_read_sees_the_writes_before_it() {
    let answers = [
        (200, "x-ms-session-token: 0:1#9#4=2\r\n", ITEM),
        // Older ones, and one of another part.
        (200, "x-ms-session-token: 0:1#8#4=3,1:-1#5\r\n", ITEM),
        // A higher version counts more than a higher number.
        (404, "x-ms-session-token: 0:2#3\r\n", ""),
        (200, "x-ms-session-token: 7:12\r\n", ITEM),
        (200, "x-ms-session-token: 7:9\r\n", ITEM),
        (200, "", ITEM),
    ];
    let (got, ()) = ask_all(&answers, |c| {
        for _ in &answers {
            c.get(&london(), "ada").unwrap();
        }
    });
    let sent: Vec<_> = got.iter().map(|got| got.field("x-ms-session-token")).collect();
    assert_eq!(sent, [None, Some("0:1#9#4=2"), Some("0:1#9#4=2,1:-1#5"), Some("0:2#3,1:-1#5"), Some("0:2#3,1:-1#5,7:12"), Some("0:2#3,1:-1#5,7:12")]);
}

#[test]
fn a_container_that_was_made_again_can_be_read_again() {
    let behind = (404, "x-ms-substatus: 1002\r\nx-ms-session-token: 0:-1#2\r\n", "");
    let answers = [(200, "x-ms-session-token: 0:-1#9\r\n", ITEM), behind, behind, (200, "x-ms-session-token: 0:-1#3\r\n", ITEM), (200, "", ITEM)];
    let (got, ()) = ask_all(&answers, |c| {
        c.get(&london(), "ada").unwrap();
        // Asking again is no help.
        for _ in 0..2 {
            assert_eq!(c.get(&london(), "ada"), Err(Error::Busy));
        }
        c.forget_session();
        for _ in 0..2 {
            c.get(&london(), "ada").unwrap();
        }
    });
    let sent: Vec<_> = got.iter().map(|got| got.field("x-ms-session-token")).collect();
    assert_eq!(sent, [None, Some("0:-1#9"), Some("0:-1#9"), None, Some("0:-1#3")]);
}

#[test]
fn the_sessions_of_old_parts_are_dropped() {
    let many = |from: usize, to: usize| (from..to).map(|n| format!("{n}:1")).collect::<Vec<_>>().join(",");
    let (full, more) = (format!("x-ms-session-token: {}\r\n", many(0, 128)), "x-ms-session-token: 5:2,128:1\r\n");
    let (got, ()) = ask_all(&[(200, &full, ITEM), (200, more, ITEM), (200, "", ITEM)], |c| {
        for _ in 0..3 {
            c.get(&london(), "ada").unwrap();
        }
    });
    assert_eq!(got[1].field("x-ms-session-token").unwrap().split(',').count(), 128);
    assert_eq!(got[2].field("x-ms-session-token"), Some("128:1"));
}

#[test]
fn no_name_leads_to_another_place() {
    let c = container("http://127.0.0.1:1").unwrap();
    let long = "x".repeat(1024);
    for id in ["", "a/b", "a\\b", ".", "..", "a\nb", &long] {
        assert!(matches!(c.get(&london(), id), Err(Error::BadName(_))), "{id}");
        assert!(matches!(c.delete(&london(), id, None), Err(Error::BadName(_))), "{id}");
        let named = Value::Object(vec![("id".to_string(), text(id))]);
        assert!(matches!(c.put(&london(), &named, When::Always), Err(Error::BadName(_))), "{id}");
        for (database, name) in [(id, "C"), ("D", id)] {
            assert!(matches!(Container::new("a", database, name, KEY, Arc::new(Roots::new())), Err(Error::BadName(_))), "{id}");
        }
    }
    let (got, _) = ask(404, "", |c| c.get(&london(), "é?x#y%2F"));
    assert_eq!(got.first, "GET /dbs/D/colls/C%201/docs/%C3%A9%3Fx%23y%252F HTTP/1.1");
}

#[test]
fn a_refusal_says_why_and_nothing_of_an_item() {
    let get = |status, fields: &str, answer: &str| ask_all(&[(status, fields, answer)], |c| c.get(&london(), "ada")).1.unwrap_err();
    assert_eq!((get(429, "", ""), get(449, "", "")), (Error::Busy, Error::Busy));
    assert_eq!(get(401, "", r#"{"code":"Unauthorized","message":"secret"}"#), Error::Forbidden);
    assert_eq!(get(403, "", r#"{"code":"Forbidden","message":"secret"}"#), Error::Service(403, "Forbidden".to_string()));
    assert_eq!(get(400, "", r#"{"code":"a secret"}"#), Error::Service(400, String::new()));
    // Not "there is no such item".
    assert_eq!(get(404, "x-ms-substatus: 1002\r\n", ""), Error::Busy);
    assert_eq!(get(404, "x-ms-substatus: 1003\r\n", ""), Error::NoTable);
    let gone = |c: &Container| (c.delete(&london(), "ada", None), c.put(&london(), &item(), When::Unchanged("1")));
    let fields = "x-ms-substatus: 1003\r\n";
    assert_eq!(ask_all(&[(404, fields, ""), (404, fields, "")], gone).1, (Err(Error::NoTable), Err(Error::NoTable)));
}

#[test]
fn a_signature_goes_over_https_only() {
    let at = |address: &str| container(address).map(|_| ());
    assert_eq!((at("https://a.documents.example:443/"), at("http://localhost:8081")), (Ok(()), Ok(())));
    assert_eq!(at("http://10.0.0.1"), Err(Error::BadName("another machine is reached over https only")));
    let new = |account: &str, key: &str| Container::new(account, "D", "C", key, Arc::new(Roots::new())).map(|_| ());
    assert_eq!(new("my-account1", KEY), Ok(()));
    for (account, key) in [("", KEY), ("a.example/", KEY), ("a", "?"), ("a", "")] {
        assert!(matches!(new(account, key), Err(Error::BadName(_))), "{account}");
    }
}
