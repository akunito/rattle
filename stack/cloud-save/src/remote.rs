// Copyright 2026 Open Rattle contributors
// SPDX-License-Identifier: Apache-2.0

//! A device's side: `Saves` over HTTP from a server with the routes of `routes.rs`.

use crate::{check_device, check_slot, head, Error, Id, Save, Saves, Slot, Version};
use client::request::Request;
use client::url::Url;
use client::{Options, Response};
use json::Value;

/// How often `load` starts again because another device changed the slot while it read.
const TRIES: usize = 4;

/// The saves of the person that the headers sign in.
pub struct Remote {
    url: String,
    device: String,
    headers: Vec<(String, String)>,
    options: Options,
}

impl Remote {
    /// `url` is where the routes are, such as `https://example.org/saves`. `device` is what the person will read when they
    /// have to choose ("Ann's laptop"); it may be empty. For `https`, `options` names the certificates to trust.
    /// Plain `http` to another machine is refused, since anyone on the way could read the headers and sign in with them.
    pub fn new(url: &str, device: &str, options: Options) -> Result<Remote, Error> {
        check_device(device)?;
        if !Url::parse(url).map_err(failed)?.is_private() {
            return Err(Error::Unavailable("another machine is reached over https only".into()));
        }
        Ok(Remote { url: url.trim_end_matches('/').to_string(), device: device.to_string(), headers: Vec::new(), options })
    }

    /// Sends this field with every request: the `Cookie` or `Authorization` that signs the person in.
    pub fn header(mut self, name: &str, value: &str) -> Remote {
        self.headers.push((name.to_string(), value.to_string()));
        self
    }

    fn ask(&self, method: &str, path: &str, body: &[u8]) -> Result<Response, Error> {
        let mut request = Request::new(method, &format!("{}{path}", self.url)).map_err(failed)?;
        for (name, value) in &self.headers {
            request = request.header(name, value).map_err(failed)?;
        }
        let response = client::send(&request.body(body), &self.options).map_err(failed)?;
        if response.status == 200 { Ok(response) } else { Err(refusal(&response)) }
    }

    /// The slot's versions as an answer gives them.
    fn slot(&self, name: &str, response: Response) -> Result<Vec<Version>, Error> {
        let slot = head::from_text(&response.body).and_then(|value| head::from_json(&value));
        slot.filter(|slot| slot.name == name && !slot.damaged).map(|slot| slot.versions).ok_or_else(unreadable)
    }

    /// Every version, or `None` when one is gone since the list was read.
    fn read(&self, slot: &str) -> Result<Option<Vec<Save>>, Error> {
        let mut saves = Vec::new();
        for version in self.slot(slot, self.ask("GET", &format!("/{slot}"), &[])?)? {
            let data = match self.ask("GET", &format!("/{slot}/{}", version.id), &[]) {
                Ok(response) => response.body,
                Err(Error::Unavailable(why)) if why == GONE => return Ok(None),
                Err(error) => return Err(error),
            };
            if Id::of(&data) != version.id {
                return Err(Error::Damaged(format!("the data of {slot} arrived cut or changed")));
            }
            saves.push(Save { version, data });
        }
        Ok(Some(saves))
    }
}

impl std::fmt::Debug for Remote {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The headers sign the person in, so they are never printed.
        f.debug_struct("Remote").field("url", &self.url).field("device", &self.device).finish_non_exhaustive()
    }
}

impl Saves for Remote {
    fn list(&self) -> Result<Vec<Slot>, Error> {
        let response = self.ask("GET", "", &[])?;
        let value = head::from_text(&response.body).ok_or_else(unreadable)?;
        let Some(Value::Array(slots)) = value.get("slots") else { return Err(unreadable()) };
        slots.iter().map(|slot| head::from_json(slot).ok_or_else(unreadable)).collect()
    }

    fn load(&self, slot: &str) -> Result<Vec<Save>, Error> {
        check_slot(slot)?;
        for _ in 0..TRIES {
            if let Some(saves) = self.read(slot)? {
                return Ok(saves);
            }
        }
        Err(Error::Unavailable("the slot changes while it is read".into()))
    }

    fn save(&self, slot: &str, data: &[u8], seen: &[Id]) -> Result<Vec<Version>, Error> {
        check_slot(slot)?;
        let path = format!("/{slot}/{}?seen={}&device={}", Id::of(data), listed(seen), encoded(&self.device));
        self.slot(slot, self.ask("PUT", &path, data)?)
    }

    fn delete(&self, slot: &str, seen: &[Id]) -> Result<Vec<Version>, Error> {
        check_slot(slot)?;
        self.slot(slot, self.ask("DELETE", &format!("/{slot}?seen={}", listed(seen)), &[])?)
    }
}

/// What `refusal` says of a version that is not in the slot any more.
const GONE: &str = "the version is gone";

fn refusal(response: &Response) -> Error {
    let value = head::from_text(&response.body);
    let code = value.as_ref().and_then(|value| value.get("error")).and_then(Value::as_str).unwrap_or("");
    match (response.status, code) {
        (401, _) => Error::NotSignedIn,
        (413, _) => Error::TooLarge,
        (400, "slot") => Error::BadSlot,
        (400, "device") => Error::BadDevice,
        (404, "version") => Error::Unavailable(GONE.into()),
        (409, "slots") => Error::TooManySlots,
        (409, "versions") => Error::TooManyVersions,
        (422, "damaged") => Error::Damaged("the upload arrived cut or changed".into()),
        // (Any other 404 too: a wrong address must not look like a person without saves.)
        (status, _) => Error::Unavailable(format!("the server answered {status}")),
    }
}

fn listed(seen: &[Id]) -> String {
    seen.iter().map(Id::to_string).collect::<Vec<_>>().join(",")
}

fn encoded(text: &str) -> String {
    text.bytes().map(|b| if b.is_ascii_alphanumeric() { char::from(b).to_string() } else { format!("%{b:02X}") }).collect()
}

fn failed(error: client::Error) -> Error {
    Error::Unavailable(format!("{error:?}"))
}

fn unreadable() -> Error {
    Error::Unavailable("the server's answer is not one of cloud-save".into())
}
