//! State that lasts: D1 databases and Durable Objects.
//!
//! A handler returns its answer at once, and a database takes time. So a
//! handler that needs one returns a question, with a function that makes the
//! answer of the results. The host (`worker.js`) asks the database and calls
//! the module again.
//!
//! Owns: statements and their values, the rows that come back, and the
//! questions of the request that is running.
//! Never absorbs: running SQL, which is the service's.

use crate::ASK;
use http::response::Response;
use json::Value as Json;
use std::cell::RefCell;

/// The largest whole number that a JavaScript number holds exactly, and all below it.
const MAX_WHOLE: i64 = (1 << 53) - 1;

/// A value beside a statement, or in a row.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Null,
    Integer(i64),
    Real(f64),
    Text(String),
    Blob(Vec<u8>),
}

impl Value {
    pub fn as_i64(&self) -> Option<i64> {
        match self {
            Value::Integer(n) => Some(*n),
            _ => None,
        }
    }

    /// A whole number too: the host does not say which of the two a column held.
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Value::Integer(n) => Some(*n as f64),
            Value::Real(n) => Some(*n),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::Text(text) => Some(text),
            _ => None,
        }
    }

    pub fn as_blob(&self) -> Option<&[u8]> {
        match self {
            Value::Blob(bytes) => Some(bytes),
            _ => None,
        }
    }

    /// For the host. A blob is the list of its bytes.
    fn to_json(&self) -> Result<Json, Failed> {
        Ok(match self {
            Value::Null => Json::Null,
            // The host would round it, and the app would not learn of it.
            Value::Integer(n) if n.unsigned_abs() > MAX_WHOLE as u64 => return Err(Failed("a whole number past 2^53".into())),
            Value::Integer(n) => Json::Number(*n as f64),
            Value::Real(n) if !n.is_finite() => return Err(Failed("a number that is not finite".into())),
            Value::Real(n) => Json::Number(*n),
            Value::Text(text) => Json::String(text.clone()),
            Value::Blob(bytes) => Json::Array(bytes.iter().map(|b| Json::Number(f64::from(*b))).collect()),
        })
    }

    fn of_json(value: &Json) -> Option<Value> {
        Some(match value {
            Json::Null => Value::Null,
            // Past 2^53 it may have been rounded on its way here, so it is no whole number to rely on.
            Json::Number(n) if n.fract() == 0.0 && n.abs() <= MAX_WHOLE as f64 => Value::Integer(*n as i64),
            Json::Number(n) => Value::Real(*n),
            Json::String(text) => Value::Text(text.clone()),
            Json::Array(bytes) => {
                let byte = |n: &Json| n.as_f64().filter(|n| n.fract() == 0.0 && (0.0..256.0).contains(n)).map(|n| n as u8);
                Value::Blob(bytes.iter().map(byte).collect::<Option<_>>()?)
            }
            Json::Bool(_) | Json::Object(_) => return None,
        })
    }
}

impl From<&str> for Value {
    fn from(text: &str) -> Value {
        Value::Text(text.to_owned())
    }
}

impl From<String> for Value {
    fn from(text: String) -> Value {
        Value::Text(text)
    }
}

impl From<i64> for Value {
    fn from(n: i64) -> Value {
        Value::Integer(n)
    }
}

impl From<i32> for Value {
    fn from(n: i32) -> Value {
        Value::Integer(i64::from(n))
    }
}

impl From<f64> for Value {
    fn from(n: f64) -> Value {
        Value::Real(n)
    }
}

impl From<Vec<u8>> for Value {
    fn from(bytes: Vec<u8>) -> Value {
        Value::Blob(bytes)
    }
}

/// One SQL statement and its values.
#[derive(Clone, Debug, PartialEq)]
pub struct Statement {
    sql: &'static str,
    values: Vec<Value>,
}

impl Statement {
    /// `sql` has a `?` for each value. It is text of the program itself, so nothing that a client sent can get into it.
    pub fn new(sql: &'static str) -> Statement {
        Statement { sql, values: Vec::new() }
    }

    /// Gives the next `?` its value.
    pub fn bind(mut self, value: impl Into<Value>) -> Statement {
        self.values.push(value.into());
        self
    }
}

/// A row: its columns by name. Of two columns with one name only the last is there, so name them with `AS`.
#[derive(Clone, Debug, PartialEq)]
pub struct Row(Vec<(String, Value)>);

impl Row {
    pub fn get(&self, column: &str) -> Option<&Value> {
        self.0.iter().find(|(name, _)| name == column).map(|(_, value)| value)
    }

    pub fn columns(&self) -> &[(String, Value)] {
        &self.0
    }
}

/// Why there are no rows, in the words of the service. For the log, not for the client.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failed(pub String);

/// The rows of each statement, in the order of the statements.
pub type Rows = Result<Vec<Vec<Row>>, Failed>;

/// What makes the answer.
type Then = Box<dyn FnOnce(Rows) -> Response>;

/// What the host is to do before there is an answer.
pub(crate) struct Ask {
    /// For the host.
    pub work: Json,
    /// None: the answer of the host's work is the client's.
    pub then: Option<Then>,
}

thread_local! {
    /// The questions that the running handler made, and how many there ever were.
    static ASKS: RefCell<(u64, Vec<(u64, Ask)>)> = const { RefCell::new((0, Vec::new())) };
}

/// The answer that stands for `ask`. On a socket, where nobody can do the work, it is a plain 500.
fn answer(ask: Ask) -> Response {
    let number = ASKS.with_borrow_mut(|(count, asks)| {
        *count += 1;
        asks.push((*count, ask));
        *count
    });
    Response::new(500).header(ASK, &number.to_string()).expect("a valid header")
}

/// Runs `handler`, and gives its answer with the question that the answer stands for. Other questions that it made
/// are dropped.
pub(crate) fn asked<T>(handler: impl FnOnce() -> T, answer: impl Fn(&T) -> Option<&Response>) -> (T, Option<Ask>) {
    ASKS.with_borrow_mut(|(_, asks)| std::mem::take(asks));
    let said = handler();
    let mut asks = ASKS.with_borrow_mut(|(_, asks)| std::mem::take(asks));
    let number = answer(&said).and_then(|response| response.headers().iter().find(|(name, _)| name == ASK)?.1.parse().ok());
    let ask = asks.iter().position(|(n, _)| Some(*n) == number).map(|at| asks.swap_remove(at).1);
    (said, ask)
}

fn statements(mut work: Vec<(String, Json)>, statements: &[Statement], then: impl FnOnce(Rows) -> Response + 'static) -> Response {
    let encode = |statement: &Statement| {
        let values = statement.values.iter().map(Value::to_json).collect::<Result<_, Failed>>()?;
        Ok(Json::Array(vec![Json::String(statement.sql.to_owned()), Json::Array(values)]))
    };
    match statements.iter().map(encode).collect() {
        Ok(encoded) => {
            work.push(("statements".into(), Json::Array(encoded)));
            answer(Ask { work: Json::Object(work), then: Some(Box::new(then)) })
        }
        Err(failed) => then(Err(failed)),
    }
}

/// Runs `run` in the D1 database that the Worker's settings call `binding`, all of them or, when one fails, none.
/// `then` makes the answer of the rows. It may ask again.
///
/// ```ignore
/// let find = Statement::new("SELECT text FROM notes WHERE id = ?").bind(id);
/// worker::d1("DB", &[find], |rows| match rows {
///     Ok(rows) => match rows[0].first().and_then(|row| row.get("text")?.as_str()) {
///         Some(text) => Response::text(200, text),
///         None => Response::text(404, "no such note"),
///     },
///     Err(_) => Response::text(500, "internal server error"),
/// })
/// ```
pub fn d1(binding: &str, run: &[Statement], then: impl FnOnce(Rows) -> Response + 'static) -> Response {
    statements(vec![("d1".into(), Json::String(binding.to_owned()))], run, then)
}

/// Like `d1`, in the database of the Durable Object that this request is in. Between asking and `then` no other
/// request runs in the object.
pub fn storage(run: &[Statement], then: impl FnOnce(Rows) -> Response + 'static) -> Response {
    statements(vec![("storage".into(), Json::Bool(true))], run, then)
}

/// Lets the Durable Object called `name` answer the request, which goes to it unchanged. `binding` is what the Worker's
/// settings call the class. Headers added to this are set on the answer that comes back.
pub fn object(binding: &str, name: &str) -> Response {
    let work = Json::Object(vec![("object".into(), Json::String(binding.to_owned())), ("name".into(), Json::String(name.to_owned()))]);
    answer(Ask { work, then: None })
}

/// Reads what the host says of its work: `{"rows": [[[[column, value], ...], ...], ...]}` or `{"error": text}`.
pub(crate) fn rows(text: &[u8]) -> Rows {
    let unreadable = || Failed("the rows cannot be read".into());
    let said = std::str::from_utf8(text).ok().and_then(|text| json::decode(text).ok()).ok_or_else(unreadable)?;
    if let Some(error) = said.get("error") {
        return Err(Failed(error.as_str().unwrap_or("no reason").to_owned()));
    }
    let list = |value: &Json| if let Json::Array(items) = value { Some(items.clone()) } else { None };
    let column = |pair: &Json| {
        let pair = list(pair)?;
        Some((pair.first()?.as_str()?.to_owned(), Value::of_json(pair.get(1)?)?))
    };
    let row = |row: &Json| list(row)?.iter().map(column).collect::<Option<_>>().map(Row);
    let result = |rows: &Json| list(rows)?.iter().map(row).collect();
    said.get("rows").and_then(list).and_then(|results| results.iter().map(result).collect()).ok_or_else(unreadable)
}
