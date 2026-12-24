//! Upload functions: large bodies in parts, read as they arrive.

use super::{IDLE, MAX_UPLOADS, PART};
use crate::{mount, Error, HttpTransport, Reply, Transport};
use http::router::Router;
use std::io::Read;
use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::Duration;

/// The largest read the body was ever given.
static LARGEST: AtomicUsize = AtomicUsize::new(0);
/// What the quiet upload's body read last.
static QUIET: Mutex<Option<String>> = Mutex::new(None);

fn fnv(hash: u64, bytes: &[u8]) -> u64 {
    bytes.iter().fold(hash, |h, &b| (h ^ b as u64).wrapping_mul(0x100000001b3))
}

const FNV_START: u64 = 0xcbf29ce484222325;

crate::upload_fn! {
    fn checksum(upload: Upload, label: String) -> Result<(String, u64, String), String> {
        let mut buf = vec![0u8; 1 << 20];
        let (mut count, mut hash) = (0u64, FNV_START);
        loop {
            let n = upload.read(&mut buf).map_err(|e| e.to_string())?;
            if n == 0 {
                return Ok((label, count, format!("{hash:016x}")));
            }
            LARGEST.fetch_max(n, Ordering::SeqCst);
            count += n as u64;
            hash = fnv(hash, &buf[..n]);
        }
    }
}

crate::upload_fn! {
    fn text(upload: Upload) -> Result<String, String> {
        let mut out = String::new();
        upload.read_to_string(&mut out).map_err(|e| e.to_string())?;
        Ok(out)
    }
}

crate::upload_fn! {
    fn limited(upload: Upload, max: u64) -> Result<u64, String> {
        let mut out = Vec::new();
        (&mut upload).take(max + 1).read_to_end(&mut out).map_err(|e| e.to_string())?;
        if out.len() as u64 > max {
            return Err("over the limit".to_string());
        }
        Ok(out.len() as u64)
    }
}

crate::upload_fn! {
    fn quiet(upload: Upload) -> Result<u64, String> {
        let mut out = Vec::new();
        let read = upload.read_to_end(&mut out);
        *QUIET.lock().unwrap() = Some(match &read {
            Ok(n) => format!("read {n}"),
            Err(e) => format!("{:?}", e.kind()),
        });
        read.map(|n| n as u64).map_err(|e| e.to_string())
    }
}

/// Set once `patient` may read.
static GO: AtomicBool = AtomicBool::new(false);

crate::upload_fn! {
    fn patient(upload: Upload) -> Result<u64, String> {
        while !GO.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(1));
        }
        std::io::copy(&mut upload, &mut std::io::sink()).map_err(|e| e.to_string())
    }
}

/// A file that is not in memory: bytes made as they are read.
struct Made {
    left: usize,
    seed: u64,
}

impl Read for Made {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = buf.len().min(self.left);
        for b in &mut buf[..n] {
            self.seed ^= self.seed << 13;
            self.seed ^= self.seed >> 7;
            self.seed ^= self.seed << 17;
            *b = self.seed as u8;
        }
        self.left -= n;
        Ok(n)
    }
}

fn serving(run: impl FnOnce(&HttpTransport)) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let server = server::Server::new(listener).unwrap();
    let stopper = server.stopper();
    let routes = vec![checksum::route(), text::route(), limited::route(), quiet::route(), patient::route()];
    let serving = std::thread::spawn(move || server.serve(mount(Router::new(), routes)));
    run(&HttpTransport::new(&format!("http://{address}")));
    stopper.stop(Duration::from_secs(5));
    serving.join().unwrap().unwrap();
}

fn post(t: &HttpTransport, name: &str, content_type: &str, body: &[u8], fields: &[(&str, &str)]) -> Reply {
    t.post_with(&crate::path(name), content_type, body.to_vec(), fields).unwrap()
}

#[test]
fn a_large_file_arrives_intact_a_part_at_a_time() {
    let size = 12 * PART + 12_345;
    assert!(size > server::MAX_BODY * 3, "larger than any one request may be");
    let mut expected = FNV_START;
    let mut made = Made { left: size, seed: 0x9e3779b97f4a7c15 };
    let mut chunk = vec![0u8; 4096];
    loop {
        let n = made.read(&mut chunk).unwrap();
        if n == 0 {
            break;
        }
        expected = fnv(expected, &chunk[..n]);
    }
    serving(|t| {
        let mut seen = Vec::new();
        let mut file = Made { left: size, seed: 0x9e3779b97f4a7c15 };
        let got = checksum::send(t, &mut file, &mut |sent| seen.push(sent), "big".to_string());
        assert_eq!(got, Ok(("big".to_string(), size as u64, format!("{expected:016x}"))));
        // Progress: once a part, each step at most a part, ending at the length.
        assert_eq!(seen.len(), size.div_ceil(PART));
        assert!(seen.windows(2).all(|w| w[0] < w[1] && w[1] - w[0] <= PART as u64), "{seen:?}");
        assert_eq!(seen.last(), Some(&(size as u64)));
    });
    // The body was handed a part at a time, never the whole file.
    let largest = LARGEST.load(Ordering::SeqCst);
    assert!(largest > 0 && largest <= PART, "largest read {largest}");
}

#[test]
fn a_part_at_the_wrong_offset_is_refused_and_changes_nothing() {
    serving(|t| {
        let json = "application/json";
        let bytes = "application/octet-stream";
        let start = post(t, "text", json, b"[]", &[("rpc-upload", "start")]);
        assert_eq!(start.status, 200);
        let id: String = crate::read_answer::<String, String>(crate::Format::Json, &start.body).unwrap();
        assert_eq!(id.len(), 32);
        let part = |offset: &str, body: &[u8]| post(t, "text", bytes, body, &[("rpc-upload", &id), ("rpc-offset", offset)]);
        let first = part("0", b"abc");
        assert_eq!(crate::read_answer::<u64, String>(crate::Format::Json, &first.body), Ok(3));
        let again = part("0", b"xyz");
        assert_eq!((again.status, again.body.as_slice()), (409, &b"the upload has 3 bytes"[..]));
        let ahead = part("9", b"xyz");
        assert_eq!(ahead.status, 409);
        let second = part("3", b"def");
        assert_eq!(crate::read_answer::<u64, String>(crate::Format::Json, &second.body), Ok(6));
        let short = post(t, "text", bytes, b"", &[("rpc-upload", &id), ("rpc-end", "5")]);
        assert_eq!(short.status, 409);
        let end = post(t, "text", bytes, b"", &[("rpc-upload", &id), ("rpc-end", "6")]);
        assert_eq!(crate::read_answer::<String, String>(crate::Format::Json, &end.body), Ok("abcdef".to_string()));
        // Ended: the id is gone. A made-up one was never there.
        let gone = post(t, "text", bytes, b"", &[("rpc-upload", &id), ("rpc-end", "6")]);
        assert_eq!(gone.status, 404);
        let unknown = post(t, "text", bytes, b"x", &[("rpc-upload", "0123456789abcdef0123456789abcdef"), ("rpc-offset", "0")]);
        assert_eq!(unknown.status, 404);
    });
}

#[test]
fn a_body_that_returns_early_gives_its_answer() {
    serving(|t| {
        let mut file = Made { left: 3 * PART, seed: 7 };
        let mut parts = 0;
        let got = limited::send(t, &mut file, &mut |_| parts += 1, 100);
        assert_eq!(got, Err(Error::Failed("over the limit".to_string())));
        assert!(parts < 3, "stopped sending once the body returned, after {parts} parts");
        let mut small = &b"hello"[..];
        assert_eq!(limited::send(t, &mut small, &mut |_| {}, 100), Ok(5));
    });
}

#[test]
fn a_quiet_client_makes_the_body_read_fail() {
    serving(|t| {
        let json = "application/json";
        let start = post(t, "quiet", json, b"[]", &[("rpc-upload", "start")]);
        let id: String = crate::read_answer::<String, String>(crate::Format::Json, &start.body).unwrap();
        let part = post(t, "quiet", "application/octet-stream", b"abc", &[("rpc-upload", &id), ("rpc-offset", "0")]);
        assert_eq!(part.status, 200);
        std::thread::sleep(IDLE * 3);
        assert_eq!(QUIET.lock().unwrap().as_deref(), Some("TimedOut"));
        let end = post(t, "quiet", "application/octet-stream", b"", &[("rpc-upload", &id), ("rpc-end", "3")]);
        assert_eq!(crate::read_answer::<u64, String>(crate::Format::Json, &end.body), Err(Error::Failed("no part came in time".to_string())));
    });
}

#[test]
fn a_start_does_not_wait_for_a_part_of_another_upload() {
    serving(|t| {
        let bytes = "application/octet-stream";
        let start = |t: &HttpTransport| {
            let reply = post(t, "patient", "application/json", b"[]", &[("rpc-upload", "start")]);
            crate::read_answer::<String, String>(crate::Format::Json, &reply.body).unwrap()
        };
        let id = start(t);
        // The body does not read yet: one part waits for it, the next for that one's place.
        assert_eq!(post(t, "patient", bytes, b"a", &[("rpc-upload", &id), ("rpc-offset", "0")]).status, 200);
        let answered = std::sync::Arc::new(AtomicBool::new(false));
        let second = std::thread::spawn({
            let (t, id, answered) = (HttpTransport::new(&t.base), id.clone(), answered.clone());
            move || {
                let reply = post(&t, "patient", bytes, b"b", &[("rpc-upload", &id), ("rpc-offset", "1")]);
                answered.store(true, Ordering::SeqCst);
                reply.status
            }
        });
        std::thread::sleep(IDLE / 6);
        assert_ne!(start(t), id);
        assert!(!answered.load(Ordering::SeqCst), "the start waited for the part of another upload");
        GO.store(true, Ordering::SeqCst);
        assert_eq!(second.join().unwrap(), 200);
        let end = post(t, "patient", bytes, b"", &[("rpc-upload", &id), ("rpc-end", "2")]);
        assert_eq!(crate::read_answer::<u64, String>(crate::Format::Json, &end.body), Ok(2));
    });
}

/// One request to `route` with these fields, and no socket.
fn ask(route: &crate::Route, content_type: &str, body: &[u8], fields: &[(&str, &str)]) -> http::response::Response {
    let fields = [("content-type", content_type)].iter().chain(fields).map(|(n, v)| (n.to_string(), v.to_string())).collect();
    let request = http::request::Request { method: "POST".into(), path: crate::path(route.name), query: None, version: (1, 1), headers: fields };
    route.answer(&server::Call { request: &request, params: Vec::new(), body, peer: None })
}

#[test]
fn uploads_left_alone_make_room_for_new_ones() {
    let route = text::route();
    let start = || ask(&route, "application/json", b"[]", &[("rpc-upload", "start")]);
    for n in 0..MAX_UPLOADS {
        assert_eq!(start().status, 200, "upload {n}");
    }
    let full = start();
    assert_eq!((full.status, full.body.as_slice()), (503, &b"too many uploads at once"[..]));
    std::thread::sleep(IDLE * 2 + Duration::from_millis(50));
    assert_eq!(start().status, 200, "an upload nobody goes on with kept its place");
}

#[test]
fn a_request_that_is_no_step_of_an_upload_is_refused() {
    let route = limited::route();
    let (json, bytes) = ("application/json", "application/octet-stream");
    let start = |content_type: &str, body: &[u8]| ask(&route, content_type, body, &[("rpc-upload", "start")]).status;
    assert_eq!(ask(&route, json, b"[9]", &[]).status, 400);
    assert_eq!(start(bytes, b"[9]"), 415);
    for body in ["9", "[9", "[]", "[9,9]", "[true]"] {
        assert_eq!(start(json, body.as_bytes()), 400, "{body}");
    }
    let begun = ask(&route, "Application/JSON ; charset=utf-8", b"[9]", &[("rpc-upload", "start")]);
    let id = crate::read_answer::<String, String>(crate::Format::Json, &begun.body).unwrap();
    let step = |content_type: &str, body: &[u8], fields: &[(&str, &str)]| {
        ask(&route, content_type, body, &[&[("rpc-upload", id.as_str())][..], fields].concat()).status
    };
    assert_eq!(step(json, b"x", &[("rpc-offset", "0")]), 415);
    assert_eq!(step(bytes, &vec![0; PART + 1], &[("rpc-offset", "0")]), 413);
    let neither: [&[(&str, &str)]; 5] = [&[], &[("rpc-offset", "x")], &[("rpc-offset", "-1")], &[("rpc-end", "x")], &[("rpc-offset", "0"), ("rpc-end", "0")]];
    for fields in neither {
        assert_eq!(step(bytes, b"", fields), 400, "{fields:?}");
    }
    // None of them changed the upload.
    assert_eq!(step(bytes, b"abc", &[("rpc-offset", " 0 ")]), 200);
    let end = ask(&route, bytes, b"", &[("rpc-upload", &id), ("rpc-end", "3")]);
    assert_eq!(crate::read_answer::<u64, String>(crate::Format::Json, &end.body), Ok(3));
}

#[test]
fn a_read_into_no_room_takes_nothing() {
    let (sender, parts) = std::sync::mpsc::sync_channel(2);
    sender.send(super::Piece::Bytes(b"abc".to_vec())).unwrap();
    sender.send(super::Piece::End).unwrap();
    let mut upload = super::Upload { parts, held: Vec::new(), at: 0, ended: false, state: Default::default() };
    assert_eq!(upload.read(&mut []).unwrap(), 0);
    let mut rest = String::new();
    upload.read_to_string(&mut rest).unwrap();
    assert_eq!(rest, "abc");
}
