// Copyright 2026 Open Rattle contributors
// SPDX-License-Identifier: Apache-2.0

//! Saves of a game or an app that follow a person from device to device.
//!
//! `Saves` is the interface: list, load, save and delete a slot. `store` keeps the saves on your own server,
//! `routes` serves them over HTTP to people who signed in, and `remote` is the device's side. A service that keeps
//! saves elsewhere can stand behind the same trait, so an app changes the service and not its code.
//!
//! A device may have been offline, so two can save the same slot without knowing of each other. No clock can say
//! which one the person wants. So a slot holds *versions*, and each save and delete says which versions the device
//! has *seen*:
//!
//! - what it has seen is replaced, and what it has not seen stays. One version is the normal case. Two are a
//!   conflict, and both are there to choose from;
//! - to settle a conflict, save the choice (or a merge) and name all the versions that `load` gave;
//! - a version's ID is the SHA-256 of its data. So an upload that was cut or damaged is noticed, saving the same
//!   data twice is no conflict, and a save can be sent again when its answer was lost;
//! - nothing is dropped to make room: a slot with too many versions refuses the next one and says so.
//!
//! What it keeps, tested in `tests.rs`: every line above; a person sees and changes only their own
//! saves; every size and count has a limit; a crash leaves a slot as it was before the save or after it.

mod head;
pub mod remote;
pub mod routes;
pub mod store;

use session::base64url;
use std::fmt;

/// The longest name of a slot.
pub const MAX_SLOT: usize = 64;
/// The longest name of a device, in characters.
pub const MAX_DEVICE: usize = 64;

/// One person's saves, on one device.
pub trait Saves {
    /// Every slot with something in it, by name. One that the server finds damaged is there too, marked as `damaged`:
    /// the person sees that it is not gone, and has their other slots. The data itself is not looked at, so damage
    /// in it is first said by `load`.
    fn list(&self) -> Result<Vec<Slot>, Error>;
    /// Every version in the slot, the newest first. None: nothing was saved there. More than one: a conflict.
    fn load(&self, slot: &str) -> Result<Vec<Save>, Error>;
    /// Saves `data` in place of the versions in `seen`: those that this device last loaded from the slot, or got back
    /// from its last `save`. Returns what the slot holds now, the newest first; more than one is a conflict.
    fn save(&self, slot: &str, data: &[u8], seen: &[Id]) -> Result<Vec<Version>, Error>;
    /// Deletes the versions in `seen`. Returns what is left: what another device saved in the meantime.
    fn delete(&self, slot: &str, seen: &[Id]) -> Result<Vec<Version>, Error>;
}

/// Which data a version holds: its SHA-256. As text, 43 characters of base64url.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Id([u8; 32]);

impl Id {
    pub fn of(data: &[u8]) -> Id {
        Id(crypto::sha256(data))
    }

    /// Reads what `Display` writes, and no other spelling of it.
    pub fn parse(text: &str) -> Option<Id> {
        base64url::decode(text).ok()?.try_into().ok().map(Id)
    }
}

impl fmt::Display for Id {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&base64url::encode(&self.0))
    }
}

impl fmt::Debug for Id {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Id({self})")
    }
}

/// What a person needs to choose between two saves.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Version {
    pub id: Id,
    /// In bytes.
    pub size: u64,
    /// When it reached the server, in seconds since 1970, by the server's clock.
    pub saved_at: u64,
    /// The name that the device gave itself. May be empty.
    pub device: String,
}

/// A version with its data.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Save {
    pub version: Version,
    pub data: Vec<u8>,
}

/// A slot and its versions, the newest first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Slot {
    pub name: String,
    pub versions: Vec<Version>,
    /// The server cannot read the slot, so `versions` is empty although something was saved there. `load`, `save` and
    /// `delete` refuse it until whoever runs the server has restored it.
    pub damaged: bool,
}

/// Why something was not done. The slot is then as it was, except after `Unavailable` from `remote`: there an answer
/// may have been lost, and the same call can be made again.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// A slot's name is 1 to `MAX_SLOT` of `A-Z a-z 0-9 _ -`.
    BadSlot,
    /// A device's name has at most `MAX_DEVICE` characters and no control characters.
    BadDevice,
    /// The data is over the limit.
    TooLarge,
    /// The person has as many slots as they may have.
    TooManySlots,
    /// The slot holds as many versions as it may: load them, choose, and save the choice.
    TooManyVersions,
    /// Nobody is signed in, or no longer.
    NotSignedIn,
    /// The data that arrived is not the data that was sent, or a file on the server is damaged. Says what.
    Damaged(String),
    /// The server or its disk did not do it. Says why.
    Unavailable(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::BadSlot => write!(f, "a slot's name is 1 to {MAX_SLOT} letters, digits, _ or -"),
            Error::BadDevice => write!(f, "a device's name is at most {MAX_DEVICE} characters, none of them a control character"),
            Error::TooLarge => f.write_str("the save is too large"),
            Error::TooManySlots => f.write_str("there is no room for another slot"),
            Error::TooManyVersions => f.write_str("the slot holds too many versions: choose one first"),
            Error::NotSignedIn => f.write_str("not signed in"),
            Error::Damaged(what) => write!(f, "damaged: {what}"),
            Error::Unavailable(why) => write!(f, "unavailable: {why}"),
        }
    }
}

impl std::error::Error for Error {}

fn check_slot(name: &str) -> Result<(), Error> {
    let fits = (1..=MAX_SLOT).contains(&name.len());
    if fits && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-') { Ok(()) } else { Err(Error::BadSlot) }
}

fn check_device(name: &str) -> Result<(), Error> {
    if name.chars().count() <= MAX_DEVICE && !name.chars().any(char::is_control) { Ok(()) } else { Err(Error::BadDevice) }
}

#[cfg(test)]
mod tests;
