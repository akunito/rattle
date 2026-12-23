//! A Worker with state: notes in a D1 database, and a counter for each name in a Durable Object.

use http::response::Response;
use http::router::Router;
use server::{Call, Handler};
use worker::{d1, object, storage, Failed, Statement, Value};

fn handler(answer: impl Fn(&Call) -> Response + Send + Sync + 'static) -> Handler {
    Box::new(answer)
}

/// For the test, which wants to see the reason. An app logs it and tells the client nothing.
fn failed(Failed(why): Failed) -> Response {
    Response::text(500, &why)
}

fn body(call: &Call) -> String {
    String::from_utf8_lossy(call.body).into_owned()
}

fn notes() -> Router<Handler> {
    Router::new()
        .route("POST", "/notes", handler(|call| {
            let make = Statement::new("CREATE TABLE IF NOT EXISTS notes (id INTEGER PRIMARY KEY, text TEXT NOT NULL UNIQUE)");
            let add = Statement::new("INSERT INTO notes (text) VALUES (?) RETURNING id").bind(body(call));
            d1("DB", &[make, add], |rows| match rows {
                Ok(rows) => Response::text(201, &format!("{:?}", rows[1][0].get("id").and_then(Value::as_i64))),
                Err(why) => failed(why),
            })
        }))
        // Two notes or none.
        .route("POST", "/pairs", handler(|call| {
            let add = Statement::new("INSERT INTO notes (text) VALUES (?)");
            d1("DB", &[add.clone().bind(body(call)), add.bind(body(call))], |rows| rows.map_or_else(failed, |_| Response::text(201, "both")))
        }))
        // Two questions, the second made of the first one's answer.
        .route("GET", "/last", handler(|_| {
            d1("DB", &[Statement::new("SELECT max(id) AS id FROM notes")], |rows| match rows {
                Ok(rows) => {
                    let id = rows[0][0].get("id").cloned().unwrap_or(Value::Null);
                    let text = Statement::new("SELECT text FROM notes WHERE id = ?").bind(id);
                    d1("DB", &[text], |rows| match rows {
                        Ok(rows) => Response::text(200, rows[0].first().and_then(|row| row.get("text")?.as_str()).unwrap_or("none")),
                        Err(why) => failed(why),
                    })
                }
                Err(why) => failed(why),
            })
            .header("X-Added", "after")
            .expect("a valid header")
        }))
        .route("GET", "/values", handler(|_| d1("DB", &[values()], shown)))
        .route("GET", "/no-binding", handler(|_| d1("NOTHING", &[], |rows| rows.map_or_else(failed, |_| Response::new(204)))))
        .route("GET", "/no-object", handler(|_| object("NOTHING", "a")))
        .route("GET", "/no-storage", handler(|_| storage(&[], |rows| rows.map_or_else(failed, |_| Response::new(204)))))
        .route("GET", "/counters/:name", handler(|call| object("COUNTERS", call.param("name").unwrap_or_default())))
        .route("POST", "/counters/:name", handler(|call| {
            object("COUNTERS", call.param("name").unwrap_or_default()).header("X-Added", "by the Worker").expect("a valid header")
        }))
}

/// A value of each kind, there and back.
fn values() -> Statement {
    Statement::new("SELECT ? AS a, ? AS b, ? AS c, ? AS d, ? AS e, 9007199254740993 AS f, typeof(?) AS g")
        .bind(Value::Null)
        .bind(-(1i64 << 53) + 1)
        .bind(0.5)
        .bind("gr\u{fc}n'; DROP TABLE notes; --")
        .bind(vec![0u8, 255])
        .bind(1)
}

fn shown(rows: worker::Rows) -> Response {
    rows.map_or_else(failed, |rows| Response::text(200, &format!("{:?}", rows[0][0].columns())))
}

fn counter() -> Router<Handler> {
    Router::new()
        .route("GET", "/counters/values", handler(|_| storage(&[values()], shown)))
        .route("GET", "/counters/:name", handler(|_| {
            let make = Statement::new("CREATE TABLE IF NOT EXISTS counted (n INTEGER)");
            storage(&[make, Statement::new("SELECT count(*) AS n FROM counted")], |rows| match rows {
                Ok(rows) => Response::text(200, &format!("{:?}", rows[1][0].get("n").and_then(Value::as_i64))),
                Err(why) => failed(why),
            })
        }))
        // Reads, then writes what it read and one more. Two requests at once must not read the same.
        .route("POST", "/counters/:name", handler(|call| {
            let fails = call.body == b"fail";
            let make = Statement::new("CREATE TABLE IF NOT EXISTS counted (n INTEGER)");
            storage(&[make, Statement::new("SELECT coalesce(max(n), 0) AS n FROM counted")], move |rows| match rows {
                Ok(rows) => {
                    let n = rows[1][0].get("n").and_then(Value::as_i64).unwrap_or_default() + 1;
                    let mut run = vec![Statement::new("INSERT INTO counted VALUES (?)").bind(n)];
                    if fails {
                        run.push(Statement::new("INSERT INTO nowhere VALUES (1)"));
                    }
                    storage(&run, move |rows| rows.map_or_else(failed, |_| Response::text(200, &n.to_string())))
                }
                Err(why) => failed(why),
            })
        }))
}

#[unsafe(no_mangle)]
pub extern "C" fn worker_start() {
    worker::start(notes());
    worker::start_object("Counter", counter());
}
