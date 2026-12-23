// Copyright 2026 Open Rattle contributors
// SPDX-License-Identifier: Apache-2.0

//! The saves over HTTP, for whoever is signed in.
//!
//! | Request | Answer |
//! |---|---|
//! | `GET /saves` | `{"slots": [SLOT, ..]}`, each as below; one that is damaged has no versions and `"damaged": true` |
//! | `GET /saves/SLOT` | `{"name": .., "versions": [{"id", "size", "saved_at", "device"}, ..]}`; no versions when nothing is there |
//! | `GET /saves/SLOT/ID` | The data of that version, 404 when the slot does not hold it (any more) |
//! | `PUT /saves/SLOT/ID?seen=ID,ID&device=NAME` | Saves the body, whose SHA-256 is ID. The slot as it is then |
//! | `DELETE /saves/SLOT?seen=ID,ID` | Deletes those versions. The slot as it is then |
//!
//! No request names a person: whose saves they are comes from the session alone, so there is no way to ask for
//! somebody else's. A refusal is `{"error": CODE}`: 401 `sign-in`, 400 `slot`, `device` or `request`, 404 `version`,
//! 409 `slots` or `versions` (too many), 413 `size`, 422 `damaged` (the body is not the one that ID names), 500
//! `server`, whose reason goes to the log of your choice and not to the client.
//!
//! The data is what a client sent, so it goes out as bytes to download, never as a page.

use crate::store::Store;
use crate::{head, Error, Id, Saves, Slot, Version};
use http::response::Response;
use http::router::{percent_decode, Router};
use json::Value;
use server::{Call, Handler};
use session::cookie::Cookies;
use session::signed::{self, Keys, Policy};
use std::sync::Arc;

/// The most versions that a request may say it has seen.
const MAX_SEEN: usize = crate::store::MAX_VERSIONS;

/// Says who sent a request: your own name for the account, or `None` when nobody is signed in.
pub type Who = Arc<dyn Fn(&Call) -> Option<String> + Send + Sync>;
/// Is told of each failure of the server itself.
pub type Report = Arc<dyn Fn(&Error) + Send + Sync>;

/// Adds the routes at `prefix`, such as `/saves`.
///
/// A page of another site cannot use them with a person's cookie as long as you add no CORS header for it, since a
/// browser asks first before it sends a `PUT` or a `DELETE` elsewhere.
pub fn routes(router: Router<Handler>, prefix: &str, store: Arc<Store>, who: Who, report: Report) -> Router<Handler> {
    let handler = |answer: fn(&Store, &str, &Call, &Report) -> Result<Response, Refusal>| -> Handler {
        let (store, who, report) = (store.clone(), who.clone(), report.clone());
        Box::new(move |call| {
            let answered = match who(call) {
                Some(person) => answer(&store, &person, call, &report),
                None => Err(Refusal::Of(Error::NotSignedIn)),
            };
            private(answered.unwrap_or_else(|refusal| refuse(refusal, &report)))
        })
    };
    router
        .route("GET", prefix, handler(list))
        .route("GET", &format!("{prefix}/:slot"), handler(look))
        .route("GET", &format!("{prefix}/:slot/:id"), handler(load))
        .route("PUT", &format!("{prefix}/:slot/:id"), handler(save))
        .route("DELETE", &format!("{prefix}/:slot"), handler(delete))
}

/// The person of a session of the `session` crate: the signed cookie `name` holds the ID of a session, and `live`
/// knows whose it is and whether it has ended.
pub fn by_session(keys: Keys, name: &str, policy: Policy, live: Arc<dyn session::store::Store>, clock: fn() -> u64) -> Who {
    let name = name.to_string();
    Arc::new(move |call| {
        let now = clock();
        let cookie = signed::read(&keys, &name, &Cookies::from_request(call.request), now, &policy).ok()?;
        live.get(std::str::from_utf8(&cookie.payload).ok()?, now).map(|session| session.user)
    })
}

enum Refusal {
    Of(Error),
    /// The request is not one of the table above.
    Request,
    NoVersion,
    /// The body is not the data that was sent.
    Cut,
}

impl From<Error> for Refusal {
    fn from(error: Error) -> Refusal {
        Refusal::Of(error)
    }
}

fn list(store: &Store, person: &str, _: &Call, report: &Report) -> Result<Response, Refusal> {
    let person = store.of(person, "")?;
    let slots = person.list()?;
    for slot in slots.iter().filter(|slot| slot.damaged) {
        // The person sees which slot it is, and whoever runs the server which file.
        if let Err(error) = person.look(&slot.name) {
            report(&error);
        }
    }
    Ok(answer(200, &Value::Object(vec![("slots".into(), Value::Array(slots.iter().map(head::to_json).collect()))])))
}

fn look(store: &Store, person: &str, call: &Call, _: &Report) -> Result<Response, Refusal> {
    let slot = param(call, "slot")?;
    // A name that is no slot's is refused and not empty.
    let versions = store.of(person, "")?.look(slot)?;
    Ok(of_slot(slot, versions))
}

fn load(store: &Store, person: &str, call: &Call, _: &Report) -> Result<Response, Refusal> {
    let id = Id::parse(param(call, "id")?).ok_or(Refusal::Request)?;
    let save = store.of(person, "")?.version(param(call, "slot")?, id)?.ok_or(Refusal::NoVersion)?;
    let mut response = Response::new(200);
    response.body = save.data;
    Ok(with(with(response, "Content-Type", "application/octet-stream"), "Content-Disposition", "attachment"))
}

fn save(store: &Store, person: &str, call: &Call, _: &Report) -> Result<Response, Refusal> {
    let slot = param(call, "slot")?;
    let id = Id::parse(param(call, "id")?).ok_or(Refusal::Request)?;
    let Query { seen, device } = query(call)?;
    let person = store.of(person, &device)?;
    if Id::of(call.body) != id {
        return Err(Refusal::Cut);
    }
    Ok(of_slot(slot, person.save(slot, call.body, &seen)?))
}

fn delete(store: &Store, person: &str, call: &Call, _: &Report) -> Result<Response, Refusal> {
    let slot = param(call, "slot")?;
    let Query { seen, device } = query(call)?;
    Ok(of_slot(slot, store.of(person, &device)?.delete(slot, &seen)?))
}

#[derive(Default)]
struct Query {
    seen: Vec<Id>,
    device: String,
}

/// Strict, because a `seen` that was misread would replace what it should keep, or make a conflict of nothing.
fn query(call: &Call) -> Result<Query, Refusal> {
    let (mut seen, mut device) = (None, None);
    for pair in call.request.query.as_deref().unwrap_or("").split('&').filter(|pair| !pair.is_empty()) {
        let (name, value) = pair.split_once('=').ok_or(Refusal::Request)?;
        let earlier = match name {
            "seen" => {
                let ids: Option<Vec<Id>> = value.split(',').filter(|id| !id.is_empty()).map(Id::parse).collect();
                seen.replace(ids.filter(|ids| ids.len() <= MAX_SEEN).ok_or(Refusal::Request)?).is_some()
            }
            "device" => device.replace(percent_decode(value).ok_or(Refusal::Request)?).is_some(),
            _ => true,
        };
        if earlier {
            return Err(Refusal::Request);
        }
    }
    Ok(Query { seen: seen.unwrap_or_default(), device: device.unwrap_or_default() })
}

fn param<'a>(call: &'a Call, name: &str) -> Result<&'a str, Refusal> {
    call.param(name).ok_or(Refusal::Request)
}

fn of_slot(slot: &str, versions: Vec<Version>) -> Response {
    answer(200, &head::to_json(&Slot { name: slot.to_string(), versions, damaged: false }))
}

fn refuse(refusal: Refusal, report: &Report) -> Response {
    let (status, code) = match refusal {
        Refusal::Request => (400, "request"),
        Refusal::NoVersion => (404, "version"),
        Refusal::Cut => (422, "damaged"),
        Refusal::Of(Error::NotSignedIn) => (401, "sign-in"),
        Refusal::Of(Error::BadSlot) => (400, "slot"),
        Refusal::Of(Error::BadDevice) => (400, "device"),
        Refusal::Of(Error::TooLarge) => (413, "size"),
        Refusal::Of(Error::TooManySlots) => (409, "slots"),
        Refusal::Of(Error::TooManyVersions) => (409, "versions"),
        Refusal::Of(error @ (Error::Damaged(_) | Error::Unavailable(_))) => {
            report(&error);
            (500, "server")
        }
    };
    answer(status, &Value::Object(vec![("error".into(), Value::String(code.into()))]))
}

fn answer(status: u16, value: &Value) -> Response {
    let mut response = Response::new(status);
    response.body = json::encode(value).into_bytes();
    with(response, "Content-Type", "application/json")
}

/// No cache keeps an answer, and no browser guesses that it is a page.
fn private(response: Response) -> Response {
    with(with(response, "Cache-Control", "no-store"), "X-Content-Type-Options", "nosniff")
}

/// Adds a field that is written in this file, and so is one that `Response` takes.
fn with(response: Response, name: &str, value: &str) -> Response {
    response.header(name, value).unwrap_or_else(|_| Response::new(500))
}
