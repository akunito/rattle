// Copyright 2026 Open Rattle contributors
// SPDX-License-Identifier: Apache-2.0

//! The saves of everybody, in a folder on the server.
//!
//! Each person has a folder and each slot a file in it: one line of JSON (`head.rs`), then the data of its versions
//! in the same order. Both names on the disk are hashes, so no name that a client chose is ever a path, and two
//! names that differ only in case stay two. A change writes the whole file anew beside the old one, flushes it and
//! renames it over the old one, so a crash leaves the old slot or the new one.
//!
//! Not `db`: that one holds everything in memory and writes everything at each commit, which is right for the
//! accounts of an app and not for a megabyte of each of them.
//!
//! One process at a time has the folder open, by a lock that ends with the process. In it, the changes of one person
//! wait for each other.

use crate::{check_device, check_slot, head, Error, Id, Save, Saves, Slot, Version};
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{self, BufRead, BufReader, ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

/// The most versions of a slot that `Limits` may allow.
pub const MAX_VERSIONS: usize = 64;
/// The longest first line of a slot's file: `MAX_VERSIONS` of the longest versions fit.
const MAX_HEAD: u64 = 64 * 1024;
/// How many locks the people share.
const LOCKS: usize = 64;

/// What one person may keep. The product of the three is the most room that they can take.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// The bytes of one save. `server` takes no body over `server::MAX_BODY`, so more than that is of no use there.
    pub bytes: usize,
    pub slots: usize,
    /// How many versions a slot holds until somebody has to choose, 2 to `MAX_VERSIONS`.
    pub versions: usize,
}

impl Default for Limits {
    /// 1 MiB, 16 slots, 8 versions.
    fn default() -> Limits {
        Limits { bytes: server::MAX_BODY, slots: 16, versions: 8 }
    }
}

pub struct Store {
    folder: PathBuf,
    limits: Limits,
    clock: fn() -> u64,
    /// A person's changes hold the one that their name falls on.
    locks: Vec<Mutex<()>>,
    /// Locked for as long as the store lives.
    _open: File,
}

impl Store {
    /// Opens the folder, or makes it. Refused while another process has it open.
    pub fn open(folder: &Path, limits: Limits) -> Result<Store, Error> {
        Store::with_clock(folder, limits, system_time)
    }

    /// The same with a clock of your own, in seconds since 1970.
    pub fn with_clock(folder: &Path, limits: Limits, clock: fn() -> u64) -> Result<Store, Error> {
        if limits.versions < 2 || limits.versions > MAX_VERSIONS {
            return Err(Error::Unavailable(format!("a slot holds 2 to {MAX_VERSIONS} versions")));
        }
        fs::create_dir_all(folder).map_err(|e| failed(folder, e))?;
        let path = folder.join("lock");
        let open = OpenOptions::new().create(true).truncate(false).write(true).open(&path).map_err(|e| failed(&path, e))?;
        match open.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => return Err(Error::Unavailable(format!("{}: another process has it open", folder.display()))),
            Err(TryLockError::Error(e)) => return Err(failed(&path, e)),
        }
        Ok(Store { folder: folder.to_path_buf(), limits, clock, locks: (0..LOCKS).map(|_| Mutex::new(())).collect(), _open: open })
    }

    /// The saves of `person`, as `device` sees them. `person` is your own name for the account, one that never goes to
    /// somebody else: an account's number, not an e-mail address. Whether they are signed in is for you to know.
    pub fn of(&self, person: &str, device: &str) -> Result<Person<'_>, Error> {
        if person.is_empty() {
            return Err(Error::NotSignedIn);
        }
        check_device(device)?;
        Ok(Person { store: self, name: crypto::sha256(person.as_bytes()), device: device.to_string() })
    }

    /// Deletes everything of `person`, for an account that is closed.
    pub fn forget(&self, person: &str) -> Result<(), Error> {
        let person = self.of(person, "")?;
        let _turn = person.turn();
        let folder = person.folder();
        match fs::remove_dir_all(&folder) {
            Err(e) if e.kind() != ErrorKind::NotFound => Err(failed(&folder, e)),
            _ => Ok(flush_folder(&self.folder)),
        }
    }
}

/// One person's saves in a `Store`.
pub struct Person<'a> {
    store: &'a Store,
    /// The hash of who it is.
    name: [u8; 32],
    device: String,
}

impl Person<'_> {
    /// One version, or `None` when the slot does not hold it (any more).
    pub fn version(&self, slot: &str, id: Id) -> Result<Option<Save>, Error> {
        let path = self.path(slot)?;
        let Some((mut file, head)) = open(&path, slot)? else { return Ok(None) };
        let mut before = 0u64;
        for version in head.versions {
            if version.id == id {
                file.seek_relative(before as i64).map_err(|e| failed(&path, e))?;
                return read_data(&mut file, version, &path).map(Some);
            }
            before += version.size;
        }
        Ok(None)
    }

    /// The versions in the slot, without their data.
    pub fn look(&self, slot: &str) -> Result<Vec<Version>, Error> {
        Ok(open(&self.path(slot)?, slot)?.map(|(_, head)| head.versions).unwrap_or_default())
    }

    fn turn(&self) -> MutexGuard<'_, ()> {
        let which = usize::from(self.name.first().copied().unwrap_or(0)) % LOCKS;
        // The lock guards files, which a thread that panicked left whole.
        self.store.locks[which].lock().unwrap_or_else(PoisonError::into_inner) // no-panic-ok: which < LOCKS, the length of locks
    }

    fn folder(&self) -> PathBuf {
        self.store.folder.join(hex(&self.name))
    }

    fn path(&self, slot: &str) -> Result<PathBuf, Error> {
        check_slot(slot)?;
        Ok(self.folder().join(format!("{}.save", hex(slot.as_bytes()))))
    }

    /// The files of the slots. What a save that was cut off left behind (`.partial`) is none.
    fn files(&self) -> Result<Vec<PathBuf>, Error> {
        let folder = self.folder();
        let entries = match fs::read_dir(&folder) {
            Ok(entries) => entries,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(failed(&folder, e)),
        };
        let mut files = Vec::new();
        for entry in entries {
            let path = entry.map_err(|e| failed(&folder, e))?.path();
            if path.extension().is_some_and(|e| e == "save") {
                files.push(path);
            }
        }
        Ok(files)
    }

    fn write(&self, path: &Path, slot: &str, saves: &[Save]) -> Result<(), Error> {
        let folder = self.folder();
        if saves.is_empty() {
            return match fs::remove_file(path) {
                Err(e) if e.kind() != ErrorKind::NotFound => Err(failed(path, e)),
                _ => Ok(flush_folder(&folder)),
            };
        }
        if !folder.exists() {
            fs::create_dir_all(&folder).map_err(|e| failed(&folder, e))?;
            flush_folder(&self.store.folder);
        }
        let partial = path.with_extension("partial");
        let shown = |e| failed(&partial, e);
        let mut line = json::encode(&head::to_json(&Slot { name: slot.to_string(), versions: versions(saves), damaged: false }));
        line.push('\n');
        let mut out = File::create(&partial).map_err(shown)?;
        out.write_all(line.as_bytes()).map_err(shown)?;
        for save in saves {
            out.write_all(&save.data).map_err(shown)?;
        }
        out.sync_all().map_err(shown)?;
        drop(out);
        fs::rename(&partial, path).map_err(shown)?;
        flush_folder(&folder);
        Ok(())
    }
}

impl Saves for Person<'_> {
    fn list(&self) -> Result<Vec<Slot>, Error> {
        let _turn = self.turn();
        let mut slots = Vec::new();
        for path in self.files()? {
            let name = slot_of(&path).ok_or_else(|| damaged(&path))?;
            slots.push(match open(&path, &name) {
                Ok(Some((_, head))) => head,
                Ok(None) => continue,
                Err(Error::Damaged(_)) => Slot { name, versions: Vec::new(), damaged: true },
                Err(error) => return Err(error),
            });
        }
        slots.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(slots)
    }

    fn load(&self, slot: &str) -> Result<Vec<Save>, Error> {
        let path = self.path(slot)?;
        let Some((mut file, head)) = open(&path, slot)? else { return Ok(Vec::new()) };
        head.versions.into_iter().map(|version| read_data(&mut file, version, &path)).collect()
    }

    fn save(&self, slot: &str, data: &[u8], seen: &[Id]) -> Result<Vec<Version>, Error> {
        let path = self.path(slot)?;
        if data.len() > self.store.limits.bytes {
            return Err(Error::TooLarge);
        }
        let _turn = self.turn();
        let before = self.load(slot)?;
        if before.is_empty() && self.files()?.len() >= self.store.limits.slots {
            return Err(Error::TooManySlots);
        }
        let version = Version { id: Id::of(data), size: data.len() as u64, saved_at: (self.store.clock)(), device: self.device.clone() };
        let after = with(before, Save { version, data: data.to_vec() }, seen);
        if after.len() > self.store.limits.versions {
            return Err(Error::TooManyVersions);
        }
        self.write(&path, slot, &after)?;
        Ok(versions(&after))
    }

    fn delete(&self, slot: &str, seen: &[Id]) -> Result<Vec<Version>, Error> {
        let path = self.path(slot)?;
        let _turn = self.turn();
        let before = self.load(slot)?;
        let count = before.len();
        let after = unseen(before, seen);
        if after.len() < count {
            self.write(&path, slot, &after)?;
        }
        Ok(versions(&after))
    }
}

/// The slot after a save: the new version first, then what the device had not seen. Data that is there already stays
/// the version it was, so a save that is sent again changes nothing.
fn with(before: Vec<Save>, new: Save, seen: &[Id]) -> Vec<Save> {
    let (mut same, others): (Vec<Save>, Vec<Save>) = before.into_iter().partition(|old| old.version.id == new.version.id);
    let mut after = vec![same.pop().unwrap_or(new)];
    after.extend(unseen(others, seen));
    after
}

fn unseen(before: Vec<Save>, seen: &[Id]) -> Vec<Save> {
    before.into_iter().filter(|old| !seen.contains(&old.version.id)).collect()
}

fn versions(saves: &[Save]) -> Vec<Version> {
    saves.iter().map(|save| save.version.clone()).collect()
}

/// The slot whose file this is, by its name alone, so that a damaged file still says which slot it was.
fn slot_of(path: &Path) -> Option<String> {
    let text = path.file_stem()?.to_str()?;
    let bytes: Option<Vec<u8>> = (0..text.len()).step_by(2).map(|at| u8::from_str_radix(text.get(at..at + 2)?, 16).ok()).collect();
    let name = String::from_utf8(bytes?).ok()?;
    (check_slot(&name).is_ok() && hex(name.as_bytes()) == text).then_some(name)
}

/// The slot's file after its head, and the head. `None`: there is no file.
fn open(path: &Path, slot: &str) -> Result<Option<(BufReader<File>, Slot)>, Error> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(failed(path, e)),
    };
    let mut file = BufReader::new(file);
    let head = read_head(&mut file, path)?;
    if head.name != slot {
        return Err(damaged(path));
    }
    Ok(Some((file, head)))
}

/// Reads the first line, and checks that the file is as long as it says.
fn read_head(file: &mut BufReader<File>, path: &Path) -> Result<Slot, Error> {
    let mut line = Vec::new();
    file.by_ref().take(MAX_HEAD).read_until(b'\n', &mut line).map_err(|e| failed(path, e))?;
    let text = line.strip_suffix(b"\n").ok_or_else(|| damaged(path))?;
    let slot = head::from_text(text).and_then(|value| head::from_json(&value)).ok_or_else(|| damaged(path))?;
    let data = slot.versions.iter().try_fold(0u64, |sum, version| sum.checked_add(version.size));
    let length = file.get_ref().metadata().map_err(|e| failed(path, e))?.len();
    if slot.versions.is_empty() || data.and_then(|data| data.checked_add(line.len() as u64)) != Some(length) {
        return Err(damaged(path));
    }
    Ok(slot)
}

fn read_data(file: &mut BufReader<File>, version: Version, path: &Path) -> Result<Save, Error> {
    let mut data = Vec::new();
    file.by_ref().take(version.size).read_to_end(&mut data).map_err(|e| failed(path, e))?;
    if Id::of(&data) != version.id {
        return Err(damaged(path));
    }
    Ok(Save { version, data })
}

/// Makes a new or removed name last. Not every system can flush a folder, and the data itself is on the disk already.
fn flush_folder(folder: &Path) {
    if let Ok(folder) = File::open(folder) {
        let _ = folder.sync_all();
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn failed(path: &Path, error: io::Error) -> Error {
    Error::Unavailable(format!("{}: {error}", path.display()))
}

fn damaged(path: &Path) -> Error {
    Error::Damaged(path.display().to_string())
}

fn system_time() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}
