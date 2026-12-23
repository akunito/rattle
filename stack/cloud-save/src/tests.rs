// Copyright 2026 Open Rattle contributors
// SPDX-License-Identifier: Apache-2.0

use crate::remote::Remote;
use crate::routes::{by_session, routes};
use crate::store::{Limits, Store, MAX_VERSIONS};
use crate::{Error, Id, Save, Saves, Slot, Version, MAX_DEVICE, MAX_SLOT};
use client::Options;
use http::router::Router;
use server::{Handler, Server, Stopper};
use session::signed::{self, Keys, Policy};
use session::store::{Memory, Store as _};
use std::fs;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const NOW: u64 = 1_800_000_000;
const COOKIE: &str = "__Host-session";

fn now() -> u64 {
    NOW
}

/// A new folder that goes away with the test.
struct Folder(PathBuf);

impl Folder {
    fn new() -> Folder {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let name = format!("cloud-save-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
        let path = std::env::temp_dir().join(name);
        let _ = fs::remove_dir_all(&path);
        Folder(path)
    }

    fn open(&self) -> Store {
        self.with(Limits::default())
    }

    fn with(&self, limits: Limits) -> Store {
        Store::with_clock(&self.0, limits, now).unwrap()
    }

    /// Every file below it but the lock.
    fn files(&self) -> Vec<PathBuf> {
        let people = fs::read_dir(&self.0).unwrap().map(|e| e.unwrap().path()).filter(|p| p.is_dir());
        people.flat_map(|p| fs::read_dir(p).unwrap().map(|e| e.unwrap().path())).collect()
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// A server with the routes, and people who sign in with the cookie of `session`.
struct Site {
    address: SocketAddr,
    stopper: Stopper,
    keys: Keys,
    live: Arc<Memory>,
    reported: Arc<Mutex<Vec<Error>>>,
    folder: Folder,
}

impl Site {
    fn new() -> Site {
        Site::with(Limits::default())
    }

    fn with(limits: Limits) -> Site {
        let folder = Folder::new();
        let store = Arc::new(folder.with(limits));
        let live = Arc::new(Memory::new(100));
        let who = by_session(keys(), COOKIE, Policy::new(3600), live.clone(), now);
        let reported = Arc::new(Mutex::new(Vec::new()));
        let log = reported.clone();
        let report = Arc::new(move |error: &Error| log.lock().unwrap().push(error.clone()));
        let router: Router<Handler> = routes(Router::new(), "/saves", store, who, report);
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = Server::new(listener).unwrap();
        let stopper = server.stopper();
        std::thread::spawn(move || server.serve(router));
        Site { address, stopper, keys: keys(), live, reported, folder }
    }

    fn cookie(&self, person: &str) -> String {
        let id = self.live.create(person, NOW, 3600).unwrap();
        format!("{COOKIE}={}", signed::sign(&self.keys, COOKIE, id.as_bytes(), NOW).unwrap())
    }

    fn device(&self, person: &str, device: &str) -> Remote {
        self.nobody(device).header("Cookie", &self.cookie(person))
    }

    fn nobody(&self, device: &str) -> Remote {
        Remote::new(&format!("http://{}/saves", self.address), device, Options::default()).unwrap()
    }

    /// The whole answer to a request written by hand.
    fn raw(&self, request: &[u8]) -> String {
        let mut stream = TcpStream::connect(self.address).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
        stream.write_all(request).unwrap();
        stream.shutdown(std::net::Shutdown::Write).unwrap();
        let mut answer = Vec::new();
        let _ = stream.read_to_end(&mut answer);
        String::from_utf8_lossy(&answer).into_owned()
    }

    fn ask(&self, cookie: &str, method: &str, path: &str, body: &str) -> String {
        let length = body.len();
        self.raw(format!("{method} {path} HTTP/1.1\r\nHost: x\r\nCookie: {cookie}\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n{body}").as_bytes())
    }
}

impl Drop for Site {
    fn drop(&mut self) {
        self.stopper.stop(Duration::from_secs(5));
    }
}

fn keys() -> Keys {
    Keys::new(&[&[7u8; 32]]).unwrap()
}

fn ids(versions: &[Version]) -> Vec<Id> {
    versions.iter().map(|v| v.id).collect()
}

fn data(saves: &[Save]) -> Vec<&[u8]> {
    saves.iter().map(|s| s.data.as_slice()).collect()
}

fn seen(saves: &[Save]) -> Vec<Id> {
    saves.iter().map(|s| s.version.id).collect()
}

/// What an app relies on, whatever stands behind the trait. `laptop` and `phone` are two devices of one person who has
/// no saves yet.
fn keeps_the_contract(laptop: &dyn Saves, phone: &dyn Saves) {
    assert_eq!(laptop.list(), Ok(vec![]));
    assert_eq!(laptop.load("one"), Ok(vec![]));

    let first = laptop.save("one", b"level 1", &[]).unwrap();
    assert_eq!(first, [Version { id: Id::of(b"level 1"), size: 7, saved_at: NOW, device: "laptop".into() }]);
    let loaded = phone.load("one").unwrap();
    assert_eq!(loaded, [Save { version: first[0].clone(), data: b"level 1".to_vec() }]);

    // The phone goes on from there, so its save takes the place of the first.
    let second = phone.save("one", b"level 2", &seen(&loaded)).unwrap();
    assert_eq!(ids(&second), [Id::of(b"level 2")]);
    // The laptop did not know that. Neither save is lost.
    let both = laptop.save("one", b"level 1, all coins", &ids(&first)).unwrap();
    assert_eq!(ids(&both), [Id::of(b"level 1, all coins"), Id::of(b"level 2")]);
    let conflict = phone.load("one").unwrap();
    assert_eq!(data(&conflict), [b"level 1, all coins".as_slice(), b"level 2"]);
    assert_eq!([&*conflict[0].version.device, &*conflict[1].version.device], ["laptop", "phone"]);

    // The person chooses one, and that settles it for both devices.
    let chosen = phone.save("one", b"level 2", &seen(&conflict)).unwrap();
    assert_eq!(ids(&chosen), [Id::of(b"level 2")]);
    assert_eq!(data(&laptop.load("one").unwrap()), [b"level 2"]);

    // An empty save is a save.
    laptop.save("Two", b"", &[]).unwrap();
    let slots = phone.list().unwrap();
    assert_eq!(slots.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["Two", "one"]);
    assert_eq!(slots[1].versions, chosen);
    assert_eq!(data(&phone.load("Two").unwrap()), [b""]);

    // A delete takes what the device had seen and no more.
    let newer = laptop.save("one", b"level 3", &ids(&chosen)).unwrap();
    assert_eq!(phone.delete("one", &ids(&chosen)), Ok(newer.clone()));
    assert_eq!(phone.delete("one", &ids(&newer)), Ok(vec![]));
    assert_eq!(phone.delete("one", &ids(&newer)), Ok(vec![]));
    assert_eq!(laptop.load("one"), Ok(vec![]));
    assert_eq!(laptop.list().unwrap().len(), 1);

    for bad in ["", "a/b", "..", "a b", "ä", &"x".repeat(MAX_SLOT + 1)] {
        assert_eq!(laptop.load(bad), Err(Error::BadSlot), "{bad:?}");
        assert_eq!(laptop.save(bad, b"x", &[]), Err(Error::BadSlot), "{bad:?}");
        assert_eq!(laptop.delete(bad, &[]), Err(Error::BadSlot), "{bad:?}");
    }
    laptop.save(&"x".repeat(MAX_SLOT), b"x", &[]).unwrap();
}

#[test]
fn a_store_keeps_the_contract() {
    let folder = Folder::new();
    let store = folder.open();
    keeps_the_contract(&store.of("7", "laptop").unwrap(), &store.of("7", "phone").unwrap());
}

#[test]
fn two_devices_over_http_keep_the_contract() {
    let site = Site::new();
    keeps_the_contract(&site.device("7", "laptop"), &site.device("7", "phone"));
}

#[test]
fn a_save_that_is_sent_again_changes_nothing() {
    let folder = Folder::new();
    let store = folder.open();
    let (laptop, phone) = (store.of("7", "laptop").unwrap(), store.of("7", "phone").unwrap());
    let first = laptop.save("one", b"a", &[]).unwrap();
    // Its answer was lost, so the device says the same again.
    assert_eq!(laptop.save("one", b"a", &[]).unwrap(), first);
    // The same data from another device is no conflict, and stays the version it was.
    assert_eq!(phone.save("one", b"a", &[]).unwrap(), first);
    // Not even when the device had seen it.
    assert_eq!(phone.save("one", b"a", &ids(&first)).unwrap(), first);
}

#[test]
fn a_full_slot_refuses_and_keeps_all_that_it_has() {
    let site = Site::with(Limits { bytes: 4, slots: 2, versions: 3 });
    let device = site.device("7", "");
    for data in [b"1", b"2", b"3"] {
        device.save("one", data, &[]).unwrap();
    }
    let before = device.load("one").unwrap();
    assert_eq!(data(&before), [b"3", b"2", b"1"]);
    assert_eq!(device.save("one", b"4", &[]), Err(Error::TooManyVersions));
    assert_eq!(device.load("one").unwrap(), before);
    assert_eq!(device.save("one", b"4", &seen(&before)).unwrap().len(), 1);

    device.save("two", b"1234", &[]).unwrap();
    assert_eq!(device.save("two", b"12345", &[]), Err(Error::TooLarge));
    assert_eq!(device.save("three", b"1", &[]), Err(Error::TooManySlots));
    // A slot that is there can still be saved, and another person has their own room.
    device.save("two", b"5", &[]).unwrap();
    site.device("8", "").save("three", b"1", &[]).unwrap();
    // Room that is given back can be used.
    device.delete("one", &[Id::of(b"4")]).unwrap();
    device.save("three", b"1", &[]).unwrap();
}

#[test]
fn the_largest_save_goes_there_and_back() {
    let site = Site::new();
    let device = site.device("7", "");
    let mut data = vec![b'a'; Limits::default().bytes];
    device.save("one", &data, &[]).unwrap();
    assert!(device.load("one").unwrap()[0].data == data);
    data.push(b'a');
    assert_eq!(device.save("one", &data, &[]), Err(Error::TooLarge));
}

#[test]
fn a_store_takes_no_limits_that_hide_conflicts() {
    let folder = Folder::new();
    for versions in [0, 1, MAX_VERSIONS + 1] {
        assert!(Store::open(&folder.0, Limits { versions, ..Limits::default() }).is_err(), "{versions}");
    }
}

#[test]
fn the_longest_head_can_be_read_again() {
    let folder = Folder::new();
    let store = folder.with(Limits { versions: MAX_VERSIONS, ..Limits::default() });
    // The longest name of a device in JSON: characters of four bytes.
    let device = store.of("7", &"\u{1F980}".repeat(MAX_DEVICE)).unwrap();
    for n in 0..MAX_VERSIONS {
        device.save(&"x".repeat(MAX_SLOT), n.to_string().as_bytes(), &[]).unwrap();
    }
    assert_eq!(device.load(&"x".repeat(MAX_SLOT)).unwrap().len(), MAX_VERSIONS);
}

#[test]
fn an_upload_that_was_cut_is_refused() {
    let site = Site::new();
    let device = site.device("7", "laptop");
    let first = device.save("one", b"level 1", &[]).unwrap();
    let (cookie, id, old) = (site.cookie("7"), Id::of(b"level 2"), first[0].id);
    let path = format!("/saves/one/{id}?seen={old}");

    // The connection ends before the body does.
    let cut = site.raw(format!("PUT {path} HTTP/1.1\r\nHost: x\r\nCookie: {cookie}\r\nContent-Length: 7\r\n\r\nleve").as_bytes());
    assert!(!cut.starts_with("HTTP/1.1 2"), "{cut}");
    assert_eq!(data(&device.load("one").unwrap()), [b"level 1"]);
    // Something on the way made the body shorter and its length with it, or changed it.
    for body in ["leve", "", "level 3"] {
        let answer = site.ask(&cookie, "PUT", &path, body);
        assert!(answer.starts_with("HTTP/1.1 422 ") && answer.ends_with(r#"{"error":"damaged"}"#), "{answer}");
        assert_eq!(data(&device.load("one").unwrap()), [b"level 1"]);
    }
    // The whole one is taken.
    assert!(site.ask(&cookie, "PUT", &path, "level 2").starts_with("HTTP/1.1 200 "));
    assert_eq!(data(&device.load("one").unwrap()), [b"level 2"]);
}

#[test]
fn a_person_never_gets_the_save_of_another() {
    let site = Site::new();
    let (ann, bob) = (site.device("ann", ""), site.device("bob", ""));
    let version = ann.save("one", b"of Ann", &[]).unwrap().remove(0);

    // Bob knows the slot and even the version. The answer is the one for a save that was never there.
    let path = |id: Id| format!("/saves/one/{id}");
    let (of_ann, of_nobody) = (site.ask(&site.cookie("bob"), "GET", &path(version.id), ""), site.ask(&site.cookie("bob"), "GET", &path(Id::of(b"x")), ""));
    assert!(of_ann.starts_with("HTTP/1.1 404 ") && of_ann.ends_with(r#"{"error":"version"}"#), "{of_ann}");
    let without_date = |answer: &str| answer.lines().filter(|l| !l.to_lowercase().starts_with("date:")).collect::<Vec<_>>().join("\n");
    assert_eq!(without_date(&of_ann), without_date(&of_nobody));
    assert_eq!(bob.list(), Ok(vec![]));
    assert_eq!(bob.load("one"), Ok(vec![]));

    // Nor can Bob change or delete it, and the same data is saved for each of them.
    assert_eq!(bob.delete("one", &[version.id]), Ok(vec![]));
    bob.save("one", b"of Bob", &[version.id]).unwrap();
    bob.save("two", b"of Ann", &[]).unwrap();
    assert_eq!(data(&ann.load("one").unwrap()), [b"of Ann"]);
    assert_eq!(ann.list().unwrap().len(), 1);
}

#[test]
fn only_a_live_session_has_saves() {
    let site = Site::new();
    let cookie = site.cookie("7");
    let device = site.nobody("").header("Cookie", &cookie);
    let id = device.save("one", b"a", &[]).unwrap()[0].id;

    let forged = format!("{COOKIE}={}", signed::sign(&Keys::new(&[&[8u8; 32]]).unwrap(), COOKIE, b"7", NOW).unwrap());
    let unknown = format!("{COOKIE}={}", signed::sign(&keys(), COOKIE, b"7", NOW).unwrap());
    for cookie in ["", "a=b", &forged, &unknown] {
        for (method, path) in [("GET", "/saves"), ("GET", "/saves/one"), ("GET", &*format!("/saves/one/{id}")), ("PUT", &*format!("/saves/one/{id}")), ("DELETE", "/saves/one")] {
            let answer = site.ask(cookie, method, path, "a");
            assert!(answer.starts_with("HTTP/1.1 401 "), "{method} {path} {cookie}: {answer}");
        }
    }
    // Signing out ends it at once, though the cookie's signature stays good.
    let session = signed::read(&keys(), COOKIE, &session::cookie::Cookies::parse(&cookie), NOW, &Policy::new(3600)).unwrap();
    site.live.delete(std::str::from_utf8(&session.payload).unwrap());
    assert_eq!(device.load("one"), Err(Error::NotSignedIn));
    assert_eq!(device.save("one", b"b", &[]), Err(Error::NotSignedIn));
}

#[test]
fn a_store_has_no_saves_of_nobody() {
    let folder = Folder::new();
    assert_eq!(folder.open().of("", "").err(), Some(Error::NotSignedIn));
}

#[test]
fn a_save_goes_out_as_a_download_that_no_cache_keeps() {
    let site = Site::new();
    let page = "<script>alert(1)</script>";
    let id = site.device("7", "").save("one", page.as_bytes(), &[]).unwrap()[0].id;
    let answer = site.ask(&site.cookie("7"), "GET", &format!("/saves/one/{id}"), "");
    for line in ["HTTP/1.1 200 ", "Content-Type: application/octet-stream\r\n", "Content-Disposition: attachment\r\n", "X-Content-Type-Options: nosniff\r\n", "Cache-Control: no-store\r\n"] {
        assert!(answer.contains(line), "{line}: {answer}");
    }
    assert!(answer.ends_with(page));
    assert!(site.ask("", "GET", "/saves", "").contains("Cache-Control: no-store\r\n"));
}

#[test]
fn a_request_that_is_not_clear_changes_nothing() {
    let site = Site::new();
    let device = site.device("7", "");
    let old = device.save("one", b"a", &[]).unwrap()[0].id;
    let (cookie, id) = (site.cookie("7"), Id::of(b"b"));
    let many = vec![old.to_string(); MAX_VERSIONS + 1].join(",");
    let long = "x".repeat(MAX_DEVICE + 1);
    for (path, code) in [
        (format!("/saves/one/{id}?seen={old}&seen={old}"), "request"),
        (format!("/saves/one/{id}?seen={old}x"), "request"),
        (format!("/saves/one/{id}?seen={many}"), "request"),
        (format!("/saves/one/{id}?seen"), "request"),
        (format!("/saves/one/{id}?sene={old}"), "request"),
        (format!("/saves/one/{id}?device=a&device=b"), "request"),
        (format!("/saves/one/{id}?device=%zz"), "request"),
        (format!("/saves/one/{id}?device=%0a"), "device"),
        (format!("/saves/one/{id}?device={long}"), "device"),
        ("/saves/one/b".to_string(), "request"),
        (format!("/saves/one/{id}="), "request"),
        (format!("/saves/o%2Fne/{id}"), "slot"),
    ] {
        let answer = site.ask(&cookie, "PUT", &path, "b");
        assert!(answer.starts_with("HTTP/1.1 400 ") && answer.ends_with(&format!(r#"{{"error":"{code}"}}"#)), "{path}: {answer}");
    }
    assert!(site.ask(&cookie, "DELETE", &format!("/saves/one?seen={old}&x=1"), "").starts_with("HTTP/1.1 400 "));
    assert_eq!(data(&device.load("one").unwrap()), [b"a"]);
    assert_eq!(device.list().unwrap().len(), 1);
    // A list of nothing is one: the device has seen nothing.
    assert!(site.ask(&cookie, "PUT", &format!("/saves/one/{id}?seen=&device="), "b").starts_with("HTTP/1.1 200 "));
    assert_eq!(device.load("one").unwrap().len(), 2);
}

#[test]
fn a_device_has_a_name_that_can_be_shown() {
    let site = Site::new();
    let name = "Ann's laptop & 100% ü";
    site.device("7", name).save("one", b"a", &[]).unwrap();
    assert_eq!(site.device("7", "").load("one").unwrap()[0].version.device, name);
    let folder = Folder::new();
    let store = folder.open();
    for bad in ["a\nb", "\u{1b}[2J", &"x".repeat(MAX_DEVICE + 1)] {
        assert_eq!(store.of("7", bad).err(), Some(Error::BadDevice));
        assert_eq!(Remote::new("http://localhost/saves", bad, Options::default()).err(), Some(Error::BadDevice));
    }
    store.of("7", &"ü".repeat(MAX_DEVICE)).unwrap();
}

#[test]
fn saves_are_there_after_a_restart_and_a_crash_leaves_a_slot_whole() {
    let folder = Folder::new();
    let store = folder.open();
    store.of("7", "laptop").unwrap().save("one", b"a", &[]).unwrap();
    drop(store);
    // The process ended while it wrote the next save: a part of it lies beside the old one.
    let [file] = &folder.files()[..] else { panic!("one file") };
    fs::write(file.with_extension("partial"), b"{\"name\":\"one\",\"vers").unwrap();
    fs::write(file.with_file_name("other.partial"), b"").unwrap();

    let store = folder.with(Limits { slots: 2, ..Limits::default() });
    let device = store.of("7", "phone").unwrap();
    let old = device.load("one").unwrap();
    assert_eq!(data(&old), [b"a"]);
    assert_eq!(device.list().unwrap().len(), 1);
    device.save("two", b"a", &[]).unwrap();
    assert_eq!(data(&[device.save("one", b"b", &seen(&old)).map(|_| device.load("one").unwrap().remove(0)).unwrap()]), [b"b"]);
}

#[test]
fn a_damaged_file_is_said_to_be_damaged() {
    let site = Site::new();
    let device = site.device("7", "");
    device.save("one", b"level 1", &[]).unwrap();
    let [file] = &site.folder.files()[..] else { panic!("one file") };
    let whole = fs::read(file).unwrap();
    let line = whole.iter().position(|b| *b == b'\n').unwrap() + 1;

    let folder = Folder::new();
    let store = folder.open();
    let person = store.of("7", "").unwrap();
    person.save("one", b"x", &[]).unwrap();
    let copy = &folder.files()[0];
    let mut flipped = whole.clone();
    *flipped.last_mut().unwrap() ^= 1;
    let longer = [&whole[..], b"x"].concat();
    let text = String::from_utf8(whole.clone()).unwrap();
    let other_slot = text.replace("one", "two");
    for bad in [&b""[..], &whole[..line - 1], &whole[..line], &whole[..whole.len() - 1], &longer, &flipped, other_slot.as_bytes(), b"{\"name\":\"one\",\"versions\":[]}\n"] {
        fs::write(copy, bad).unwrap();
        assert!(matches!(person.load("one"), Err(Error::Damaged(_))), "{}", String::from_utf8_lossy(bad));
        // It is not replaced either, so whoever runs the server can still look at it.
        assert!(matches!(person.save("one", b"new", &[]), Err(Error::Damaged(_))));
        assert_eq!(fs::read(copy).unwrap(), bad);
    }
    fs::write(copy, &whole).unwrap();
    assert_eq!(data(&person.load("one").unwrap()), [b"level 1"]);

    // The client learns that the server failed. Where the file lies is for the log alone.
    fs::write(file, &flipped).unwrap();
    let answer = site.ask(&site.cookie("7"), "GET", &format!("/saves/one/{}", Id::of(b"level 1")), "");
    assert!(answer.starts_with("HTTP/1.1 500 ") && answer.ends_with(r#"{"error":"server"}"#), "{answer}");
    assert_eq!(*site.reported.lock().unwrap(), [Error::Damaged(file.display().to_string())]);
}

#[test]
fn a_damaged_slot_is_in_the_list_by_its_name() {
    let site = Site::new();
    let device = site.device("7", "");
    device.save("One", b"level 1", &[]).unwrap();
    let file = site.folder.files().remove(0);
    let two = device.save("two", b"level 2", &[]).unwrap();
    let whole = fs::read(&file).unwrap();
    let other_slot = String::from_utf8(whole.clone()).unwrap().replace("One", "one");
    for bad in [&b""[..], b"\0\0\0\0", &whole[..whole.len() - 1], other_slot.as_bytes()] {
        fs::write(&file, bad).unwrap();
        site.reported.lock().unwrap().clear();
        let expected = [
            Slot { name: "One".into(), versions: vec![], damaged: true },
            Slot { name: "two".into(), versions: two.clone(), damaged: false },
        ];
        assert_eq!(device.list().unwrap(), expected, "{}", String::from_utf8_lossy(bad));
        assert_eq!(*site.reported.lock().unwrap(), [Error::Damaged(file.display().to_string())]);
        // It is not an empty slot, and nothing takes its place.
        assert!(matches!(device.load("One"), Err(Error::Unavailable(_))));
        assert!(matches!(device.save("One", b"new", &[]), Err(Error::Unavailable(_))));
        assert!(matches!(device.delete("One", &[Id::of(b"level 1")]), Err(Error::Unavailable(_))));
        assert_eq!(fs::read(&file).unwrap(), bad);
    }
    fs::write(&file, &whole).unwrap();
    assert!(device.list().unwrap().iter().all(|slot| !slot.damaged && slot.versions.len() == 1));

    // A file whose name is not one that the store gives is not passed over either.
    fs::write(file.with_file_name("6F.save"), &whole).unwrap();
    assert!(matches!(device.list(), Err(Error::Unavailable(_))));
}

#[test]
fn a_damaged_slot_in_an_answer_is_never_an_empty_one() {
    let marked = |text: Vec<u8>, mark: &str| [&text[..text.len() - 1], mark.as_bytes(), b"}"].concat();
    let not_read = Err(Error::Unavailable("the server's answer is not one of cloud-save".into()));
    let empty = || slot_of(&[]);
    assert_eq!(answers(vec![(200, marked(empty(), r#","damaged":true"#))]).load("one"), not_read);
    // A list says so in one way only, and never of a slot that has versions.
    let list = |slot: Vec<u8>| answers(vec![(200, [b"{\"slots\":[", &slot[..], b"]}"].concat())]).list().map(|slots| slots[0].damaged);
    assert_eq!(list(marked(empty(), r#","damaged":true"#)), Ok(true));
    for bad in [marked(empty(), r#","damaged":false"#), marked(empty(), r#","damaged":1"#), marked(slot_of(&[b"a"]), r#","damaged":true"#)] {
        assert_eq!(list(bad).err(), not_read.clone().err());
    }
}

#[test]
fn saves_at_the_same_time_all_stay() {
    let site = Site::new();
    std::thread::scope(|scope| {
        for n in 0..8 {
            let device = site.device("7", &n.to_string());
            scope.spawn(move || device.save("one", n.to_string().as_bytes(), &[]).unwrap());
        }
    });
    let mut devices: Vec<String> = site.device("7", "").load("one").unwrap().into_iter().map(|s| s.version.device).collect();
    devices.sort();
    assert_eq!(devices, ["0", "1", "2", "3", "4", "5", "6", "7"]);
}

#[test]
fn a_folder_is_open_once() {
    let folder = Folder::new();
    let store = folder.open();
    assert!(matches!(Store::open(&folder.0, Limits::default()), Err(Error::Unavailable(_))));
    drop(store);
    folder.open();
}

#[test]
fn a_closed_account_leaves_nothing() {
    let folder = Folder::new();
    let store = folder.open();
    store.of("7", "").unwrap().save("one", b"a", &[]).unwrap();
    store.of("8", "").unwrap().save("one", b"b", &[]).unwrap();
    store.forget("7").unwrap();
    store.forget("7").unwrap();
    assert_eq!(folder.files().len(), 1);
    assert_eq!(store.of("7", "").unwrap().list(), Ok(vec![]));
    assert_eq!(data(&store.of("8", "").unwrap().load("one").unwrap()), [b"b"]);
}

/// A server that gives these answers, one to each connection.
fn answers(answers: Vec<(u16, Vec<u8>)>) -> Remote {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/saves/", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for (status, body) in answers {
            let (mut stream, _) = listener.accept().unwrap();
            let mut head = Vec::new();
            let mut byte = [0];
            while !head.ends_with(b"\r\n\r\n") && stream.read(&mut byte).unwrap() == 1 {
                head.push(byte[0]);
            }
            let line = format!("HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
            stream.write_all(&[line.as_bytes(), &body].concat()).unwrap();
        }
    });
    Remote::new(&url, "", Options::default()).unwrap()
}

fn slot_of(data: &[&[u8]]) -> Vec<u8> {
    let versions: Vec<String> = data.iter().map(|d| format!(r#"{{"id":"{}","size":{},"saved_at":1,"device":""}}"#, Id::of(d), d.len())).collect();
    format!(r#"{{"name":"one","versions":[{}]}}"#, versions.join(",")).into_bytes()
}

#[test]
fn a_device_takes_no_damaged_download() {
    let remote = answers(vec![(200, slot_of(&[b"level 1"])), (200, b"level".to_vec())]);
    assert!(matches!(remote.load("one"), Err(Error::Damaged(_))));
}

#[test]
fn a_load_starts_again_when_the_slot_changed_meanwhile() {
    let gone = || (404, br#"{"error":"version"}"#.to_vec());
    let remote = answers(vec![(200, slot_of(&[b"a"])), gone(), (200, slot_of(&[b"b"])), (200, b"b".to_vec())]);
    assert_eq!(data(&remote.load("one").unwrap()), [b"b"]);
    let forever = (0..4).flat_map(|_| [(200, slot_of(&[b"a"])), gone()]).collect();
    assert!(matches!(answers(forever).load("one"), Err(Error::Unavailable(_))));
}

#[test]
fn an_answer_that_is_not_one_is_never_an_empty_slot() {
    let twice = slot_of(&[b"a", b"a"]);
    let of_two = String::from_utf8(slot_of(&[])).unwrap().replace("one", "two").into_bytes();
    let (text, minus) = (String::from_utf8(slot_of(&[b"a"])).unwrap(), "\"size\":-1");
    let bad = [
        (200, b"".to_vec()), (200, b"<html>".to_vec()), (200, b"{}".to_vec()), (404, b"not found".to_vec()), (500, slot_of(&[])), (206, slot_of(&[])),
        (200, twice), (200, of_two), (200, text.replace("\"size\":1", minus).into_bytes()), (200, text.replace("\"size\":1", "\"size\":0.5").into_bytes()),
        (200, text.replace("\"device\":\"\"", "\"device\":\"\\n\"").into_bytes()),
    ];
    for answer in bad {
        let shown = String::from_utf8_lossy(&answer.1).into_owned();
        // Refused for what it says, not because this server has no second answer.
        let Err(Error::Unavailable(why)) = answers(vec![answer]).load("one") else { panic!("{shown}") };
        assert!(why.contains("is not one of cloud-save") || why.contains("the server answered"), "{shown}: {why}");
    }
}

#[test]
fn what_signs_a_person_in_does_not_cross_a_network_in_the_clear() {
    let made = |url: &str| Remote::new(url, "laptop", Options::default()).map(|_| ());
    for url in ["https://game.example/saves", "http://localhost:8080/saves", "http://127.0.0.1/saves", "http://[::1]/saves"] {
        assert_eq!(made(url), Ok(()), "{url}");
    }
    for url in ["http://game.example/saves", "http://192.168.0.7/saves", "http://localhost.game.example/saves"] {
        assert_eq!(made(url), Err(Error::Unavailable("another machine is reached over https only".into())), "{url}");
    }
    assert!(matches!(made("game.example/saves"), Err(Error::Unavailable(_))));
}

#[test]
fn what_signs_a_person_in_is_not_printed() {
    let remote = Remote::new("http://localhost/saves", "laptop", Options::default()).unwrap().header("Cookie", "secret");
    assert!(!format!("{remote:?}").contains("secret"));
}

#[test]
fn no_part_of_the_code_can_panic_by_construction() {
    // A program built with Rattle aborts on a panic, so no request may have a way to one.
    for (file, source) in [
        ("head.rs", include_str!("head.rs")),
        ("lib.rs", include_str!("lib.rs")),
        ("remote.rs", include_str!("remote.rs")),
        ("routes.rs", include_str!("routes.rs")),
        ("store.rs", include_str!("store.rs")),
    ] {
        let found = no_panic::sites(source);
        assert!(found.is_empty(), "{file} can panic here: {found:?}");
    }
}
