// Copyright 2026 Open Rattle contributors
// SPDX-License-Identifier: Apache-2.0

//! Firestore of Google Cloud: get, put, delete and query documents.

use crate::{word, Error, When};
use aws::base64;
use client::request::Request;
use client::{Options, Roots};
use google_storage::Tokens;
use json::Value as Json;
use object_store::encode::encode_segment;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

const SERVICE: &str = "https://firestore.googleapis.com";

/// What a token has to be good for, for `Tokens::of_key_file_for`.
pub const SCOPE: &str = "https://www.googleapis.com/auth/datastore";

/// The longest answer. A document has at most 1 MiB; JSON makes that longer, up to six bytes for one.
const MAX_ANSWER: usize = 16 * 1024 * 1024;

/// The longest name of a collection, a document or a field, by the service's list of limits.
const MAX_NAME: usize = 1500;

/// The fields of a document by name.
pub type Fields = BTreeMap<String, Value>;

/// The value of a field.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Null,
    Bool(bool),
    Integer(i64),
    Double(f64),
    /// A moment as RFC 3339 writes it, such as `2026-12-23T10:00:00Z`. The service keeps microseconds.
    Time(String),
    Text(String),
    Bytes(Vec<u8>),
    /// The full name of a document: `projects/P/databases/D/documents/users/ada`.
    Reference(String),
    /// A place on earth, in degrees.
    Place { latitude: f64, longitude: f64 },
    /// The service refuses a list that is directly in a list.
    List(Vec<Value>),
    Map(Fields),
}

impl From<&str> for Value {
    fn from(text: &str) -> Value {
        Value::Text(text.to_string())
    }
}

impl From<i64> for Value {
    fn from(number: i64) -> Value {
        Value::Integer(number)
    }
}

/// A document, as it was read.
#[derive(Clone, Debug, PartialEq)]
pub struct Document {
    /// Its name in its collection.
    pub id: String,
    pub fields: Fields,
    /// Which write it is from: for `When::Unchanged`.
    pub version: String,
}

/// Which documents of a collection, and in which order.
#[derive(Clone, Copy, Debug)]
pub struct Query<'a> {
    /// Fields and the values that they have to have.
    pub equal: &'a [(&'a str, &'a Value)],
    /// The field that orders the documents, and the part of its values to read. A document without this field is left
    /// out. `None`: all, by their names.
    pub by: Option<(&'a str, Range<'a>)>,
    /// From the last to the first.
    pub descending: bool,
    /// The most documents to give. When fewer come back, there are no more.
    pub limit: u32,
    /// The last document of the page before.
    pub after: Option<&'a Document>,
}

impl Query<'_> {
    /// The first `limit` documents by their names.
    pub fn all(limit: u32) -> Query<'static> {
        Query { equal: &[], by: None, descending: false, limit, after: None }
    }
}

/// A part of the values of a field.
#[derive(Clone, Copy, Debug)]
pub enum Range<'a> {
    All,
    Below(&'a Value),
    AtMost(&'a Value),
    Above(&'a Value),
    AtLeast(&'a Value),
    /// Both ends are a part of it.
    Between(&'a Value, &'a Value),
}

/// One database.
pub struct Database {
    address: String,
    /// `projects/P/databases/D/documents`, where every full name of a document begins.
    root: String,
    tokens: Arc<Tokens>,
    options: Options,
}

impl Database {
    /// The database called `name` of a project; the first one of a project is called `(default)`. The certificate of the
    /// service has to chain to one of `roots`.
    pub fn new(project: &str, name: &str, tokens: Arc<Tokens>, roots: Arc<Roots>) -> Result<Database, Error> {
        Database::at(SERVICE, project, name, tokens, roots)
    }

    /// The same at another address: that of a region, or an emulator on this machine. A plain `http` address of another
    /// machine is refused.
    pub fn at(address: &str, project: &str, name: &str, tokens: Arc<Tokens>, roots: Arc<Roots>) -> Result<Database, Error> {
        let fits = |text: &str| !text.is_empty() && !text.starts_with('.') && text.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.:()".contains(&b));
        if !fits(project) || !fits(name) {
            return Err(Error::BadName("not the name of a project or a database"));
        }
        let address = crate::address(address)?;
        let options = Options { timeout: Duration::from_secs(10), max_body: MAX_ANSWER, tls: Some(roots), ..Options::default() };
        Ok(Database { address, root: format!("projects/{project}/databases/{name}/documents"), tokens, options })
    }

    /// The full name of a document, as `Value::Reference` has it.
    pub fn name(&self, path: &[&str]) -> Result<String, Error> {
        if path.is_empty() || path.len() % 2 != 0 {
            return Err(Error::BadName("the path of a document has a name for each collection and each document"));
        }
        Ok(format!("{}{}", self.root, joined(path, |name| name.to_string())?))
    }

    /// The document at `path`, as the last write left it. The path is a collection and a name in it, and so on for a
    /// collection that belongs to a document: `["users", "ada", "letters", "7"]`.
    pub fn get(&self, path: &[&str]) -> Result<Option<Document>, Error> {
        let name = self.name(path)?;
        // Asked for in this way, the answer tells a document that is missing from a database that is.
        let asked = object(vec![("documents", Json::Array(vec![text(&name)]))]);
        let mut found = None;
        for part in parts(self.call("", "batchGet", &asked)?)? {
            let result = match (part.get("found"), part.get("missing").and_then(Json::as_str)) {
                (Some(document), None) => Some(read_document(document, &name).ok_or(Error::Unreadable)?),
                (None, Some(missing)) if missing == name => None,
                _ => return Err(Error::Unreadable),
            };
            if found.replace(result).is_some() {
                return Err(Error::Unreadable);
            }
        }
        found.ok_or(Error::Unreadable)
    }

    /// Writes the whole document, and gives its new version. Fields that it had and `fields` does not are gone after this.
    pub fn put(&self, path: &[&str], fields: &Fields, when: When<'_>) -> Result<String, Error> {
        let document = object(vec![("name", text(&self.name(path)?)), ("fields", map(fields))]);
        let result = self.write(("update", document), when)?;
        result.get("updateTime").and_then(Json::as_str).map(str::to_string).ok_or(Error::Unreadable)
    }

    /// Deletes the document. With `seen`, only when it still has this version. Without, it is no error when there is none.
    /// Collections that belong to it stay.
    pub fn delete(&self, path: &[&str], seen: Option<&str>) -> Result<(), Error> {
        self.write(("delete", text(&self.name(path)?)), seen.map_or(When::Always, When::Unchanged)).map(|_| ())
    }

    /// The documents of a collection that `query` asks for, as the last writes left them. The path ends with the
    /// collection: `["users", "ada", "letters"]`. The service answers `FAILED_PRECONDITION` when it needs an index that the
    /// database does not have.
    pub fn query(&self, collection: &[&str], query: &Query<'_>) -> Result<Vec<Document>, Error> {
        let (Some((id, parent)), 1) = (collection.split_last(), collection.len() % 2) else {
            return Err(Error::BadName("the path of a collection has one name more than that of a document"));
        };
        let start = format!("{}{}/", self.root, joined(collection, |name| name.to_string())?);
        let asked = object(vec![("structuredQuery", structured(id, query, &start)?)]);
        let mut documents = Vec::new();
        for part in parts(self.call(&joined(parent, encode_segment)?, "runQuery", &asked)?)? {
            match part.get("document") {
                Some(document) => {
                    let name = document.get("name").and_then(Json::as_str).ok_or(Error::Unreadable)?;
                    if !name.strip_prefix(&start).is_some_and(|id| !id.is_empty() && !id.contains('/')) {
                        return Err(Error::Unreadable);
                    }
                    documents.push(read_document(document, name).ok_or(Error::Unreadable)?);
                }
                // How far it is, or that there is no document.
                None if part.get("readTime").is_some() => {}
                None => return Err(Error::Unreadable),
            }
        }
        Ok(documents)
    }

    /// One write, and what the service says of it.
    fn write(&self, what: (&str, Json), when: When<'_>) -> Result<Json, Error> {
        let mut write = vec![what];
        match when {
            When::Always => {}
            When::Absent => write.push(("currentDocument", object(vec![("exists", Json::Bool(false))]))),
            When::Unchanged(version) => write.push(("currentDocument", object(vec![("updateTime", text(version))]))),
        }
        let asked = object(vec![("writes", Json::Array(vec![object(write)]))]);
        let answer = self.call("", "commit", &asked).map_err(|error| match (when, error) {
            (When::Absent, Error::Service(_, word)) if word == "ALREADY_EXISTS" => Error::Changed,
            (When::Unchanged(_), Error::Service(_, word)) if word == "FAILED_PRECONDITION" => Error::Changed,
            // There was one when the version was read.
            (When::Unchanged(_), Error::NoTable) => Error::Changed,
            (_, error) => error,
        })?;
        match answer.get("writeResults") {
            Some(Json::Array(results)) if results.len() == 1 => Ok(results[0].clone()),
            _ => Err(Error::Unreadable),
        }
    }

    /// Sends `asked`, a second time only when the service refused the token: then nothing was done.
    fn call(&self, parent: &str, action: &str, asked: &Json) -> Result<Json, Error> {
        let url = format!("{}/v1/{}{parent}:{action}", self.address, self.root);
        let body = json::encode(asked);
        for _ in 0..2 {
            let token = self.tokens.get().map_err(|error| Error::NoToken(error.to_string()))?;
            let request = Request::new("POST", &url)
                .and_then(|r| r.header("Authorization", &token.header()))
                .and_then(|r| r.header("Content-Type", "application/json"))
                .map_err(Error::Connection)?;
            let response = client::send(&request.body(body.as_bytes()), &self.options).map_err(Error::Connection)?;
            let answer = crate::read(&response.body);
            match response.status {
                200 => return answer.ok_or(Error::Unreadable),
                401 => self.tokens.forget(&token),
                status => {
                    let error = answer.as_ref().and_then(|answer| match answer {
                        Json::Array(parts) => parts.first()?.get("error"),
                        answer => answer.get("error"),
                    });
                    return Err(refused(status, error));
                }
            }
        }
        Err(Error::Forbidden)
    }
}

/// The path with a `/` before each name. No name can lead to another place than its own.
fn joined(path: &[&str], write: fn(&str) -> String) -> Result<String, Error> {
    let bad = |name: &&str| name.contains('/') || *name == "." || *name == ".." || !known(name);
    if path.iter().any(bad) {
        return Err(Error::BadName("a name in a path has 1 to 1500 bytes and no /, and is not ., .. or like __this__"));
    }
    Ok(path.iter().map(|name| format!("/{}", write(name))).collect())
}

/// Not empty, not too long, and not one that has a meaning for the service, such as `__name__`.
fn known(name: &str) -> bool {
    let reserved = name.len() >= 4 && name.starts_with("__") && name.ends_with("__");
    (1..=MAX_NAME).contains(&name.len()) && !reserved
}

/// The name of a field where a path of fields is asked for. In quotes, a dot in it is a dot.
fn quoted(name: &str) -> Result<Json, Error> {
    if !known(name) {
        return Err(Error::BadName("the name of a field has 1 to 1500 bytes and is not like __this__"));
    }
    let simple = name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') && !name.starts_with(|c: char| c.is_ascii_digit());
    let path = if simple { name.to_string() } else { format!("`{}`", name.replace('\\', "\\\\").replace('`', "\\`")) };
    Ok(field(&path))
}

fn field(path: &str) -> Json {
    object(vec![("fieldPath", text(path))])
}

fn structured(collection: &str, query: &Query<'_>, start: &str) -> Result<Json, Error> {
    let mut filters = Vec::new();
    for (name, value) in query.equal {
        filters.push(match value {
            Value::Null => object(vec![("unaryFilter", object(vec![("field", quoted(name)?), ("op", text("IS_NULL"))]))]),
            Value::Double(n) if n.is_nan() => object(vec![("unaryFilter", object(vec![("field", quoted(name)?), ("op", text("IS_NAN"))]))]),
            value => compare(name, "EQUAL", value)?,
        });
    }
    if let Some((name, range)) = query.by {
        match range {
            Range::All => {}
            Range::Below(a) => filters.push(compare(name, "LESS_THAN", a)?),
            Range::AtMost(a) => filters.push(compare(name, "LESS_THAN_OR_EQUAL", a)?),
            Range::Above(a) => filters.push(compare(name, "GREATER_THAN", a)?),
            Range::AtLeast(a) => filters.push(compare(name, "GREATER_THAN_OR_EQUAL", a)?),
            Range::Between(a, b) => {
                filters.push(compare(name, "GREATER_THAN_OR_EQUAL", a)?);
                filters.push(compare(name, "LESS_THAN_OR_EQUAL", b)?);
            }
        }
    }
    let direction = if query.descending { "DESCENDING" } else { "ASCENDING" };
    let order = |field| object(vec![("field", field), ("direction", text(direction))]);
    // The names last: documents with the same value have an order too, so that a page ends at a certain place.
    let (mut orders, mut place) = (Vec::new(), Vec::new());
    if let Some((name, _)) = query.by {
        orders.push(order(quoted(name)?));
        if let Some(after) = query.after {
            place.push(write(after.fields.get(name).ok_or(Error::BadName("the document to go on after has no such field"))?));
        }
    }
    orders.push(order(field("__name__")));

    let mut asked = vec![("from", Json::Array(vec![object(vec![("collectionId", text(collection))])]))];
    if !filters.is_empty() {
        asked.push(("where", object(vec![("compositeFilter", object(vec![("op", text("AND")), ("filters", Json::Array(filters))]))])));
    }
    asked.push(("orderBy", Json::Array(orders)));
    if let Some(after) = query.after {
        place.push(write(&Value::Reference(format!("{start}{}", after.id))));
        asked.push(("startAt", object(vec![("values", Json::Array(place)), ("before", Json::Bool(false))])));
    }
    asked.push(("limit", Json::Number(f64::from(query.limit))));
    Ok(object(asked))
}

fn compare(name: &str, op: &str, value: &Value) -> Result<Json, Error> {
    Ok(object(vec![("fieldFilter", object(vec![("field", quoted(name)?), ("op", text(op)), ("value", write(value))]))]))
}

fn object(fields: Vec<(&str, Json)>) -> Json {
    Json::Object(fields.into_iter().map(|(name, value)| (name.to_string(), value)).collect())
}

fn text(text: &str) -> Json {
    Json::String(text.to_string())
}

fn map(fields: &Fields) -> Json {
    Json::Object(fields.iter().map(|(name, value)| (name.clone(), write(value))).collect())
}

/// `{"stringValue": "text"}` and so on: one field, named after the type.
fn write(value: &Value) -> Json {
    let (name, value) = match value {
        Value::Null => ("nullValue", Json::Null),
        Value::Bool(yes) => ("booleanValue", Json::Bool(*yes)),
        Value::Integer(number) => ("integerValue", Json::String(number.to_string())),
        Value::Double(number) => ("doubleValue", double(*number)),
        Value::Time(time) => ("timestampValue", text(time)),
        Value::Text(string) => ("stringValue", text(string)),
        Value::Bytes(bytes) => ("bytesValue", Json::String(base64::encode(bytes))),
        Value::Reference(name) => ("referenceValue", text(name)),
        Value::Place { latitude, longitude } => {
            ("geoPointValue", object(vec![("latitude", double(*latitude)), ("longitude", double(*longitude))]))
        }
        Value::List(all) => ("arrayValue", object(vec![("values", Json::Array(all.iter().map(write).collect()))])),
        Value::Map(fields) => ("mapValue", object(vec![("fields", map(fields))])),
    };
    object(vec![(name, value)])
}

/// JSON has no number for these three. Of a place, the service then sees that it is none, and refuses it.
fn double(number: f64) -> Json {
    match number {
        _ if number.is_finite() => Json::Number(number),
        _ if number.is_nan() => text("NaN"),
        _ => text(if number > 0.0 { "Infinity" } else { "-Infinity" }),
    }
}

/// The other way. `None` for a type that is not known here. The service leaves out what is empty, and a 0 of a place.
fn read(value: &Json) -> Option<Value> {
    let Json::Object(fields) = value else { return None };
    let [(name, value)] = fields.as_slice() else { return None };
    let string = |value: &Json| value.as_str().map(str::to_string);
    Some(match (name.as_str(), value) {
        ("nullValue", Json::Null) => Value::Null,
        ("booleanValue", Json::Bool(yes)) => Value::Bool(*yes),
        ("integerValue", value) => Value::Integer(value.as_str()?.parse().ok()?),
        ("doubleValue", Json::Number(number)) => Value::Double(*number),
        ("doubleValue", value) => Value::Double(match value.as_str()? {
            "NaN" => f64::NAN,
            "Infinity" => f64::INFINITY,
            "-Infinity" => f64::NEG_INFINITY,
            _ => return None,
        }),
        ("timestampValue", value) => Value::Time(string(value)?),
        ("stringValue", value) => Value::Text(string(value)?),
        ("bytesValue", value) => Value::Bytes(base64::decode(value.as_str()?)?),
        ("referenceValue", value) => Value::Reference(string(value)?),
        ("geoPointValue", place @ Json::Object(_)) => {
            let degrees = |name| place.get(name).map_or(Some(0.0), Json::as_f64);
            Value::Place { latitude: degrees("latitude")?, longitude: degrees("longitude")? }
        }
        ("arrayValue", list @ Json::Object(_)) => Value::List(match list.get("values") {
            Some(Json::Array(all)) => all.iter().map(read).collect::<Option<_>>()?,
            Some(_) => return None,
            None => Vec::new(),
        }),
        ("mapValue", map @ Json::Object(_)) => Value::Map(read_fields(map)?),
        _ => return None,
    })
}

fn read_fields(of: &Json) -> Option<Fields> {
    match of.get("fields") {
        Some(Json::Object(fields)) => fields.iter().map(|(name, value)| Some((name.clone(), read(value)?))).collect(),
        Some(_) => None,
        None => Some(Fields::new()),
    }
}

/// The document, if it is the one called `name`.
fn read_document(document: &Json, name: &str) -> Option<Document> {
    if document.get("name")?.as_str()? != name {
        return None;
    }
    let id = name.rsplit('/').next()?.to_string();
    Some(Document { id, fields: read_fields(document)?, version: document.get("updateTime")?.as_str()?.to_string() })
}

/// The parts of an answer that comes in parts. An error can follow after the first ones.
fn parts(answer: Json) -> Result<Vec<Json>, Error> {
    let Json::Array(parts) = answer else { return Err(Error::Unreadable) };
    match parts.iter().find_map(|part| part.get("error")) {
        Some(error) => Err(refused(200, Some(error))),
        None => Ok(parts),
    }
}

fn refused(status: u16, error: Option<&Json>) -> Error {
    match word(error.and_then(|error| error.get("status"))) {
        word if word == "RESOURCE_EXHAUSTED" || word == "ABORTED" => Error::Busy,
        word if word == "PERMISSION_DENIED" => Error::Forbidden,
        word if word == "NOT_FOUND" => Error::NoTable,
        word => Error::Service(status, word),
    }
}
