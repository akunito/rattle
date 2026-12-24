// Copyright 2026 Open Rattle contributors
// SPDX-License-Identifier: Apache-2.0

//! `cloud_db`: reads and writes items in a document or key-value database of a cloud. See issue #1429.
//!
//! Owns: `Error`, `When`, and one module for each database: `dynamodb` of AWS, `firestore` of Google Cloud, `cosmos` of Azure.
//! Each has the values of its own service: no common type could hold them all and lose nothing. Never absorbs: making or
//! changing a table, an object mapper, or a cache.
//!
//! The properties it keeps, tested in `tests.rs` and `tests/`: a write with a condition changes nothing when the condition
//! does not hold, and says so (`Error::Changed`); names and values of the caller are never a part of an expression, a query
//! or another path, so none can change what is asked; a number keeps every digit that the service keeps; an item that
//! cannot be read whole, or is another than the one asked for, is an error; an error holds nothing of an item; no
//! request is sent twice, but for one that the service refused for its token.

use client::url::Url;
use json::Value;
use std::fmt;

pub mod cosmos;
pub mod dynamodb;
pub mod firestore;
#[cfg(test)]
mod tests;

/// What has to be true of the document that is there now, or the write is not done. For Firestore and Cosmos DB, which
/// give every document a version. DynamoDB has none: see `dynamodb::If`.
#[derive(Clone, Copy, Debug)]
pub enum When<'a> {
    /// Write in any case.
    Always,
    /// There is no such document yet.
    Absent,
    /// It is there and still has this version: nobody wrote it since it was read.
    Unchanged(&'a str),
}

/// Why a request was not done. No text in it is or holds an item or a key of the account.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// The address, a key or a name is not one that is used here. Says why.
    BadName(&'static str),
    /// The role of this container gave no keys. Nothing was sent.
    Role(object_store::role::Error),
    /// The condition of the write did not hold. Nothing was written.
    Changed,
    /// Too many requests for now. Nothing was written: the same can be sent again after a while.
    Busy,
    /// There is no such table, database or container.
    NoTable,
    /// No token could be had to ask with. Says why.
    NoToken(String),
    /// The account may not do this, or the service refused the key or the token.
    Forbidden,
    /// Any other refusal: its status, and the service's word for it if there is one. After a status from 500 on, a
    /// write may have been done.
    Service(u16, String),
    /// No answer. A write may have been done.
    Connection(client::Error),
    /// The answer is not what the service sends. A write may have been done.
    Unreadable,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::BadName(why) => f.write_str(why),
            Error::Role(error) => error.fmt(f),
            Error::Changed => f.write_str("the condition of the write did not hold"),
            Error::Busy => f.write_str("too many requests for now"),
            Error::NoTable => f.write_str("no such table, database or container"),
            Error::NoToken(why) => write!(f, "no token: {why}"),
            Error::Forbidden => f.write_str("the account may not do this"),
            Error::Service(status, word) => write!(f, "the service answered {status} {word}"),
            Error::Connection(error) => write!(f, "no answer: {error:?}"),
            Error::Unreadable => f.write_str("the answer cannot be read"),
        }
    }
}

impl std::error::Error for Error {}

/// The address without a `/` at its end, if a token may go there.
fn address(address: &str) -> Result<String, Error> {
    let url = Url::parse(address).map_err(|_| Error::BadName("the address is not a URL"))?;
    if !url.is_private() {
        return Err(Error::BadName("another machine is reached over https only"));
    }
    if url.target != "/" {
        return Err(Error::BadName("the address has a path"));
    }
    Ok(address.trim_end_matches('/').to_string())
}

/// The answer, if it is JSON.
fn read(body: &[u8]) -> Option<Value> {
    json::decode(std::str::from_utf8(body).ok()?).ok()
}

/// The service's word for a refusal. Anything but a short word is left out: it could hold a part of an item.
fn word(value: Option<&Value>) -> String {
    let word = value.and_then(Value::as_str).unwrap_or("");
    let short = word.len() <= 64 && word.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
    if short { word.to_string() } else { String::new() }
}
