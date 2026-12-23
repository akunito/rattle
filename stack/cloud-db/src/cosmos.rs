// Copyright 2026 Open Rattle contributors
// SPDX-License-Identifier: Apache-2.0

//! Cosmos DB of Azure, over its API for NoSQL: get, put, delete and query items of one container.

use crate::{word, Error, When};
use aws::base64;
use client::request::Request;
use client::{Options, Response, Roots};
use json::Value;
use object_store::encode::encode_segment;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// The version of the API that the requests are written for.
const VERSION: &str = "2018-12-31";

/// The longest answer. The service stops a page at 4 MB.
const MAX_ANSWER: usize = 16 * 1024 * 1024;

/// The longest id of an item, by the service's list of limits.
const MAX_ID: usize = 1023;

/// The most parts of a container that a session is kept for. More than this are parts that were split since.
const MAX_SESSIONS: usize = 128;

/// One container. An item is a JSON object; its `id` and the value of its partition key say which one it is. The service
/// keeps numbers as 64-bit floating point, as `json::Value` does.
pub struct Container {
    address: String,
    /// `dbs/D/colls/C`, as the signature has it.
    link: String,
    /// The same in a URL.
    path: String,
    key: Vec<u8>,
    options: Options,
    /// How far each part of the container was when it answered. Sent along, so that a read sees the writes before it.
    sessions: Mutex<BTreeMap<String, String>>,
}

/// A query in the service's SQL, on the items with one partition key.
#[derive(Clone, Copy, Debug)]
pub struct Query<'a> {
    pub partition: &'a [Value],
    /// Text of the program, so that nothing a user wrote can get into it: that goes into `parameters`.
    pub sql: &'static str,
    /// The values for names such as `@city` in `sql`.
    pub parameters: &'a [(&'a str, &'a Value)],
    /// The most items in a page.
    pub limit: u32,
    /// `Page::next` of the page before.
    pub after: Option<&'a str>,
}

/// Some of what a query asks for.
#[derive(Clone, Debug, PartialEq)]
pub struct Page {
    /// Whole items after `SELECT *`, or else what the query makes of them.
    pub items: Vec<Value>,
    /// If there may be more: what goes into `Query::after`. A page can have no items and still have this.
    pub next: Option<String>,
}

/// Which write an item that was read is from: for `When::Unchanged`.
pub fn version(item: &Value) -> Option<&str> {
    item.get("_etag")?.as_str()
}

impl Container {
    /// The container of a database of an account. `key` is a key of the account, as the portal shows it. The certificate of
    /// the service has to chain to one of `roots`.
    pub fn new(account: &str, database: &str, name: &str, key: &str, roots: Arc<Roots>) -> Result<Container, Error> {
        if account.is_empty() || !account.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-') {
            return Err(Error::BadName("not the name of an account"));
        }
        Container::at(&format!("https://{account}.documents.azure.com"), database, name, key, roots)
    }

    /// The same at another address: that of another cloud, or an emulator on this machine. A plain `http` address of another
    /// machine is refused.
    pub fn at(address: &str, database: &str, name: &str, key: &str, roots: Arc<Roots>) -> Result<Container, Error> {
        let (database_path, name_path) = (encoded(database)?, encoded(name)?);
        let key = base64::decode(key).filter(|key| !key.is_empty()).ok_or(Error::BadName("the key is not base64"))?;
        Ok(Container {
            address: crate::address(address)?,
            link: format!("dbs/{database}/colls/{name}"),
            path: format!("dbs/{database_path}/colls/{name_path}"),
            key,
            options: Options { timeout: Duration::from_secs(10), max_body: MAX_ANSWER, tls: Some(roots), ..Options::default() },
            sessions: Mutex::new(BTreeMap::new()),
        })
    }

    /// The item called `id`. `partition` is the value of its partition key; with a key of several levels, one for each.
    pub fn get(&self, partition: &[Value], id: &str) -> Result<Option<Value>, Error> {
        let response = self.call("GET", Some(id), partition, &[], "")?;
        if missing(&response) {
            return Ok(None);
        }
        let item = answer(&response, &[200])?;
        written(&item, id)?;
        Ok(Some(item))
    }

    /// Writes the whole item, and gives its new version. `item` has an `id` and the partition key that `partition` says.
    pub fn put(&self, partition: &[Value], item: &Value, when: When<'_>) -> Result<String, Error> {
        let id = item.get("id").and_then(Value::as_str).ok_or(Error::BadName("the item has no id"))?;
        encoded(id)?;
        finite(item)?;
        let body = json::encode(item);
        let json = ("Content-Type", "application/json");
        let response = match when {
            When::Always => self.call("POST", None, partition, &[json, ("x-ms-documentdb-is-upsert", "true")], &body),
            When::Absent => self.call("POST", None, partition, &[json], &body),
            When::Unchanged(version) => self.call("PUT", Some(id), partition, &[json, ("If-Match", version)], &body),
        }?;
        match (when, response.status) {
            (When::Absent, 409) | (When::Unchanged(_), 412) => return Err(Error::Changed),
            // There was one when the version was read.
            (When::Unchanged(_), _) if missing(&response) => return Err(Error::Changed),
            _ => {}
        }
        written(&answer(&response, &[200, 201])?, id)
    }

    /// Deletes the item. With `seen`, only when it still has this version. Without, it is no error when there is none.
    pub fn delete(&self, partition: &[Value], id: &str, seen: Option<&str>) -> Result<(), Error> {
        let condition = seen.map(|version| ("If-Match", version));
        let response = self.call("DELETE", Some(id), partition, condition.as_slice(), "")?;
        match (response.status, seen) {
            (204, _) => Ok(()),
            (412, Some(_)) => Err(Error::Changed),
            (_, Some(_)) if missing(&response) => Err(Error::Changed),
            (_, None) if missing(&response) => Ok(()),
            _ => Err(refused(&response)),
        }
    }

    /// One page of what `query` asks for.
    pub fn query(&self, query: &Query<'_>) -> Result<Page, Error> {
        let mut parameters = Vec::new();
        for (name, value) in query.parameters {
            let rest = name.strip_prefix('@').unwrap_or("");
            if rest.is_empty() || !rest.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
                return Err(Error::BadName("a parameter has a name such as @city"));
            }
            finite(value)?;
            parameters.push(object(vec![("name", Value::String(name.to_string())), ("value", (*value).clone())]));
        }
        let body = object(vec![("query", Value::String(query.sql.to_string())), ("parameters", Value::Array(parameters))]);
        let limit = query.limit.to_string();
        let mut fields = vec![
            ("Content-Type", "application/query+json"),
            ("x-ms-documentdb-isquery", "True"),
            ("x-ms-max-item-count", limit.as_str()),
        ];
        fields.extend(query.after.map(|after| ("x-ms-continuation", after)));
        let response = self.call("POST", None, query.partition, &fields, &json::encode(&body))?;
        let next = response.header("x-ms-continuation").filter(|next| !next.is_empty()).map(str::to_string);
        match answer(&response, &[200])? {
            Value::Object(fields) => match fields.into_iter().find(|(name, _)| name == "Documents") {
                Some((_, Value::Array(items))) => Ok(Page { items, next }),
                _ => Err(Error::Unreadable),
            },
            _ => Err(Error::Unreadable),
        }
    }

    /// Sends one request on the item called `id`, or on all of them, and gives any answer.
    fn call(&self, method: &str, id: Option<&str>, partition: &[Value], fields: &[(&str, &str)], body: &str) -> Result<Response, Error> {
        let mut url = format!("{}/{}/docs", self.address, self.path);
        let mut link = self.link.clone();
        if let Some(id) = id {
            url += &format!("/{}", encoded(id)?);
            link += &format!("/docs/{id}");
        }
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX));
        let date = datetime::http::format(now);
        let partition = partition_key(partition)?;
        let authorization = sign(&self.key, method, "docs", &link, &date);
        let session = self.session();
        let mut all = vec![
            ("authorization", authorization.as_str()),
            ("x-ms-date", date.as_str()),
            ("x-ms-version", VERSION),
            ("x-ms-documentdb-partitionkey", partition.as_str()),
        ];
        if !session.is_empty() {
            all.push(("x-ms-session-token", session.as_str()));
        }
        let mut request = Request::new(method, &url).map_err(Error::Connection)?;
        for (name, value) in all.iter().chain(fields) {
            request = request.header(name, value).map_err(Error::Connection)?;
        }
        let response = client::send(&request.body(body.as_bytes()), &self.options).map_err(Error::Connection)?;
        if let Some(session) = response.header("x-ms-session-token") {
            self.keep(session);
        }
        Ok(response)
    }

    /// Forgets which writes were seen. A read after this may miss a write from before it, for a short time.
    ///
    /// For one case: somebody deleted the container and made it again under the same name while this program ran. The
    /// service then cannot find the writes that were seen, and each read gives `Error::Busy` for good. After a busy
    /// moment that passes there is no need for it.
    pub fn forget_session(&self) {
        self.sessions.lock().unwrap_or_else(PoisonError::into_inner).clear();
    }

    fn session(&self) -> String {
        let sessions = self.sessions.lock().unwrap_or_else(PoisonError::into_inner);
        sessions.iter().map(|(part, token)| format!("{part}:{token}")).collect::<Vec<_>>().join(",")
    }

    /// Keeps the newer of two for each part: the answers of two threads can arrive in the other order.
    fn keep(&self, session: &str) {
        let mut sessions = self.sessions.lock().unwrap_or_else(PoisonError::into_inner);
        for (part, token) in session.split(',').filter_map(|each| each.split_once(':')) {
            if sessions.get(part).is_some_and(|old| place(token) < place(old)) {
                continue;
            }
            if sessions.len() >= MAX_SESSIONS && !sessions.contains_key(part) {
                sessions.clear();
            }
            sessions.insert(part.to_string(), token.to_string());
        }
    }
}

/// How far a session is: `12`, or `version#12#…` where a higher version counts more.
fn place(token: &str) -> Option<(i64, i64)> {
    let mut parts = token.split('#');
    let first = parts.next()?.parse().ok()?;
    match parts.next() {
        Some(second) => Some((first, second.parse().ok()?)),
        None => Some((i64::MIN, first)),
    }
}

/// The value of `authorization`, by the service's page on access control.
pub(crate) fn sign(key: &[u8], method: &str, kind: &str, link: &str, date: &str) -> String {
    let text = format!("{}\n{kind}\n{link}\n{}\n\n", method.to_lowercase(), date.to_lowercase());
    let signature = base64::encode(&crypto::hmac::hmac_sha256(key, text.as_bytes()));
    encode_segment(&format!("type=master&ver=1.0&sig={signature}"))
}

/// A name as a URL has it, if it can lead to no other place than its own.
fn encoded(name: &str) -> Result<String, Error> {
    let bad = |c: char| c == '/' || c == '\\' || c.is_control();
    if name.is_empty() || name.len() > MAX_ID || name == "." || name == ".." || name.contains(bad) {
        return Err(Error::BadName("a name has 1 to 1023 bytes and no /, \\ or control character, and is not . or .."));
    }
    Ok(encode_segment(name))
}

/// The values as a list in JSON, in ASCII only, as a field of a request has to be.
fn partition_key(values: &[Value]) -> Result<String, Error> {
    if values.is_empty() || values.iter().any(|value| matches!(value, Value::Array(_) | Value::Object(_))) {
        return Err(Error::BadName("a partition key is one or more texts, numbers, true, false or null"));
    }
    values.iter().try_for_each(finite)?;
    let mut ascii = String::new();
    for c in json::encode(&Value::Array(values.to_vec())).chars() {
        if matches!(c, ' '..='~') {
            ascii.push(c);
        } else {
            for unit in c.encode_utf16(&mut [0; 2]) {
                ascii += &format!("\\u{unit:04x}");
            }
        }
    }
    Ok(ascii)
}

/// JSON would have a null in the place of these numbers, and so would the item.
fn finite(value: &Value) -> Result<(), Error> {
    match value {
        Value::Number(number) if !number.is_finite() => Err(Error::BadName("an item holds no NaN and nothing infinite")),
        Value::Array(all) => all.iter().try_for_each(finite),
        Value::Object(fields) => fields.iter().try_for_each(|(_, value)| finite(value)),
        _ => Ok(()),
    }
}

fn object(fields: Vec<(&str, Value)>) -> Value {
    Value::Object(fields.into_iter().map(|(name, value)| (name.to_string(), value)).collect())
}

/// The version of the item in an answer, if it is the one called `id`.
fn written(item: &Value, id: &str) -> Result<String, Error> {
    match (item.get("id").and_then(Value::as_str), version(item)) {
        (Some(found), Some(version)) if found == id => Ok(version.to_string()),
        _ => Err(Error::Unreadable),
    }
}

/// What an answer says in detail; 0 for nothing.
fn detail(response: &Response) -> &str {
    response.header("x-ms-substatus").unwrap_or("0")
}

/// Whether there is no such item. With a detail, a 404 means something else.
fn missing(response: &Response) -> bool {
    response.status == 404 && detail(response) == "0"
}

fn answer(response: &Response, good: &[u16]) -> Result<Value, Error> {
    if !good.contains(&response.status) {
        return Err(refused(response));
    }
    crate::read(&response.body).ok_or(Error::Unreadable)
}

fn refused(response: &Response) -> Error {
    match (response.status, detail(response)) {
        // 449: another write was under way. 404 with 1002: the part that answered is behind this session.
        (429 | 449, _) | (404, "1002") => Error::Busy,
        (401, _) => Error::Forbidden,
        (404, _) => Error::NoTable,
        (status, _) => Error::Service(status, word(crate::read(&response.body).as_ref().and_then(|body| body.get("code")))),
    }
}
