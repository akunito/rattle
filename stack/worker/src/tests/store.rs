//! D1 and Durable Objects, with this test as the host. `test.py` asks real ones on this machine.

use super::*;
use crate::abi::worker_resume;
use crate::{d1, object, storage, Failed, Rows, Statement, Value as Cell};

fn found(number: usize, text: &str) -> Value {
    put(text.as_bytes());
    assert_eq!(worker_resume(number), 1);
    json::decode(&String::from_utf8(output()).unwrap()).unwrap()
}

fn ask(said: &Value) -> String {
    json::encode(said.get("ask").unwrap())
}

fn shown(rows: Rows) -> Response {
    match rows {
        Ok(rows) => Response::text(200, &format!("{rows:?}")),
        Err(Failed(why)) => Response::text(500, &why),
    }
}

fn get(target: &str, answer: impl Fn(&server::Call) -> Response + Send + Sync + 'static) {
    crate::start(Router::<Handler>::new().route("GET", target, Box::new(answer)));
}

#[test]
fn a_statement_goes_to_the_host_with_its_values_beside_it() {
    get("/notes/:id", |call| {
        let id = call.param("id").unwrap_or_default().to_owned();
        let find = Statement::new("SELECT text FROM notes WHERE id = ?").bind(id).bind(7).bind(0.5).bind(vec![0, 255]).bind(Cell::Null);
        let text = |rows: Rows| match rows {
            Ok(rows) => Response::text(200, rows[0][0].get("text").and_then(Cell::as_str).unwrap_or("none")),
            Err(_) => Response::text(500, "internal server error"),
        };
        d1("DB", &[find], text).header("X-Added", "by a middleware").unwrap()
    });
    let evil = "/notes/'%20OR%201=1;--";
    for method in ["GET", "HEAD"] {
        let (said, number) = begin(&head(method, evil, &[]), b"");
        assert_eq!(ask(&said), r#"{"d1":"DB","statements":[["SELECT text FROM notes WHERE id = ?",["' OR 1=1;--",7,0.5,[0,255],null]]]}"#);
        let said = found(number, r#"{"rows":[[[["id",1],["text","milk"]]]]}"#);
        assert_eq!(said.get("ask"), Some(&Value::Null));
        let seen = finish(&said, number);
        assert_eq!((seen.status, seen.length), (200, Some(4)));
        assert_eq!(seen.body, if method == "GET" { b"milk".as_slice() } else { b"" });
        let headers = [("Content-Type", "text/plain; charset=utf-8"), ("X-Added", "by a middleware")];
        assert_eq!(seen.headers, headers.map(|(name, value)| (name.to_owned(), value.to_owned())));
    }
}

#[test]
fn an_answer_may_ask_again_and_only_the_question_it_returns_counts() {
    get("/", |_| {
        let _ = d1("OTHER", &[], shown);
        storage(&[Statement::new("SELECT 1")], |_| {
            let last = d1("DB", &[Statement::new("SELECT 2")], |_| crate::pass());
            let _ = d1("OTHER", &[], shown);
            last
        })
    });
    let (said, number) = begin(&head("GET", "/", &[]), b"");
    assert_eq!(ask(&said), r#"{"storage":true,"statements":[["SELECT 1",[]]]}"#);
    let said = found(number, r#"{"rows":[[]]}"#);
    assert_eq!((ask(&said).as_str(), said.get("pass")), (r#"{"d1":"DB","statements":[["SELECT 2",[]]]}"#, Some(&Value::Bool(false))));
    let said = found(number, r#"{"rows":[[]]}"#);
    assert_eq!((said.get("ask"), said.get("pass")), (Some(&Value::Null), Some(&Value::Bool(true))));
    assert_eq!(worker_resume(number), 0, "nothing was asked");
    assert_eq!(worker_resume(number), 0, "and that answer is gone");
}

#[test]
fn what_a_number_cannot_hold_never_leaves_and_rows_that_cannot_be_read_are_an_error() {
    get("/:n", |call| {
        let value = match call.param("n").unwrap_or_default() {
            "nan" => Cell::Real(f64::NAN),
            n => Cell::Integer(n.parse().unwrap()),
        };
        d1("DB", &[Statement::new("SELECT ?").bind(value)], shown)
    });
    for (n, why) in [
        ("nan", "a number that is not finite"),
        ("9007199254740992", "a whole number past 2^53"),
        ("-9007199254740992", "a whole number past 2^53"),
        ("-9223372036854775808", "a whole number past 2^53"),
    ] {
        let (said, number) = begin(&head("GET", &format!("/{n}"), &[]), b"");
        assert_eq!(said.get("ask"), Some(&Value::Null), "{n}");
        assert_eq!(finish(&said, number).body, why.as_bytes(), "{n}");
    }
    for (back, want) in [
        (r#"{"error":"no such table"}"#, "no such table"),
        ("", "the rows cannot be read"),
        ("{}", "the rows cannot be read"),
        (r#"{"rows":[[[["a",{}]]]]}"#, "the rows cannot be read"),
        (r#"{"rows":[[[["a",[256]]]]]}"#, "the rows cannot be read"),
        (r#"{"rows":[[[["a",[0.5]]]]]}"#, "the rows cannot be read"),
        (r#"{"rows":[[],[[["a",[0,255]],["b",-3],["c",1.5],["d",9007199254740992]]]]}"#,
            r#"[[], [Row([("a", Blob([0, 255])), ("b", Integer(-3)), ("c", Real(1.5)), ("d", Real(9007199254740992.0))])]]"#),
    ] {
        let (_, number) = begin(&head("GET", "/9007199254740991", &[]), b"");
        let said = found(number, back);
        assert_eq!(String::from_utf8(finish(&said, number).body).unwrap(), want, "{back}");
    }
}

#[test]
fn an_object_has_an_app_of_its_own() {
    crate::start(Router::<Handler>::new().route("GET", "/rooms/:name", Box::new(|call| object("ROOMS", call.param("name").unwrap_or_default()))));
    crate::start_object("Room", Router::<Handler>::new().route("GET", "/rooms/:name", Box::new(|_| Response::text(200, "in the room"))));
    let request = head("GET", "/rooms/a%2Fb", &[]);
    let (said, number) = begin(&request, b"");
    assert_eq!(ask(&said), r#"{"object":"ROOMS","name":"a/b"}"#);
    assert_eq!(said.get("headers"), Some(&Value::Array(Vec::new())), "no header of ours is set on the object's answer");
    worker_cancel(number);
    let inside = request.replacen('{', r#"{"object":"Room","#, 1);
    assert_eq!(worker(&inside, b"").body, b"in the room");
}

#[test]
fn on_a_socket_a_question_is_a_500() {
    let router = Router::<Handler>::new().route("GET", "/", Box::new(|_| d1("DB", &[], shown)));
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    std::thread::spawn(move || server::serve(listener, router));
    assert_eq!(socket(address, "GET", "/", &[], b"").status, 500);
}
