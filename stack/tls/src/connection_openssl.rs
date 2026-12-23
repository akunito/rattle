//! A live OpenSSL client against `ServerConnection`: `openssl s_client` connects over TCP on the loopback
//! address, the whole handshake runs, one line goes to the server and comes back, and the client ends the
//! connection with a `close_notify`. Nothing in this crate made the client's bytes.
//!
//! The key and the certificate are made by `openssl` for each run and are thrown away with it. Where `openssl`
//! is not installed the test prints why and passes: a skip, not a check. Under `CI` a skip fails (`usable`).

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use crate::connection::{EcdsaP256, Limits, ServerConfig, ServerConnection, Status, SystemRandom};

const LIMIT: Duration = Duration::from_secs(30);
const CHACHA20: &str = "TLS_CHACHA20_POLY1305_SHA256";
const AES_128: &str = "TLS_AES_128_GCM_SHA256";
const AES_256: &str = "TLS_AES_256_GCM_SHA384";

fn openssl(args: &[&str]) -> Option<Vec<u8>> {
    let out = Command::new("openssl").args(args).output().ok()?;
    out.status.success().then_some(out.stdout)
}

/// Whether the live tests can run with the program that says `version` of itself. Only OpenSSL 3 and 4: other
/// programs called `openssl` (LibreSSL on macOS) take other options. Without one the tests are skipped, and a skip
/// passes; so under `ci` it is a failure, or the live tests would go dead one day and stay green.
pub(crate) fn usable(version: Option<&str>, ci: bool) -> bool {
    let why = match version {
        Some(version) if ["OpenSSL 3.", "OpenSSL 4."].iter().any(|known| version.starts_with(known)) => return true,
        Some(version) => format!("`openssl version` says {version:?}, the options here are those of OpenSSL 3 and 4"),
        None => "no `openssl` program on the path, so nothing live to test against".to_string(),
    };
    assert!(!ci, "CI must run the live OpenSSL tests, but {why}");
    println!("skipped: {why}");
    false
}

/// `usable` for the `openssl` on the path.
pub(crate) fn openssl_is_usable() -> bool {
    let version = openssl(&["version"]).map(|v| String::from_utf8_lossy(&v).trim().to_string());
    usable(version.as_deref(), std::env::var_os("CI").is_some())
}

#[test]
fn a_live_test_that_cannot_run_is_skipped_at_home_and_fails_in_ci() {
    for version in ["OpenSSL 3.0.13 30 Jan 2024", "OpenSSL 4.1.1 1 Dec 2026"] {
        assert!(usable(Some(version), true) && usable(Some(version), false), "{version}");
    }
    for version in [None, Some("LibreSSL 3.3.6"), Some("OpenSSL 1.1.1w  11 Sep 2023"), Some("OpenSSL 9.9.0")] {
        assert!(!usable(version, false), "{version:?}");
        assert!(std::panic::catch_unwind(|| usable(version, true)).is_err(), "a skip passed in CI: {version:?}");
    }
}

struct Folder(PathBuf);

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Writes `bytes` to the client and keeps a copy.
fn send(stream: &mut TcpStream, sent: &mut Vec<u8>, bytes: Vec<u8>) {
    sent.extend_from_slice(&bytes);
    stream.write_all(&bytes).ok();
}

/// What the server saw of one connection.
struct Seen {
    status: Status,
    echoed: Vec<u8>,
    clean_end: bool,
    /// Whether a HelloRetryRequest was among the bytes that the server wrote.
    retried: bool,
}

fn serve(listener: TcpListener, config: Arc<ServerConfig>) -> Seen {
    let (mut stream, _) = listener.accept().expect("a client");
    stream.set_read_timeout(Some(Duration::from_millis(50))).unwrap();
    let mut conn = ServerConnection::new(config, Box::new(SystemRandom));
    let started = Instant::now();
    let mut status = conn.status();
    let mut echoed = Vec::new();
    let mut sent = Vec::new();
    let mut buf = [0u8; 4096];
    let mut input_end = false;
    while started.elapsed() < LIMIT {
        match stream.read(&mut buf) {
            Ok(0) => input_end = true,
            Ok(n) => {
                let mut at = 0;
                while at < n {
                    match conn.receive(&buf[at..n]) {
                        Ok(taken) => at += taken,
                        Err(_) => break,
                    }
                    let data = conn.read(1 << 16);
                    echoed.extend_from_slice(&data);
                    conn.write(&data).ok();
                    send(&mut stream, &mut sent, conn.output());
                    if at < n && matches!(conn.status(), Status::Failed(_)) {
                        break;
                    }
                }
            }
            Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
            Err(_) => input_end = true,
        }
        if matches!(conn.status(), Status::Connected { .. }) {
            status = conn.status();
        }
        send(&mut stream, &mut sent, conn.output());
        match conn.status() {
            Status::Closing => {
                conn.close();
                send(&mut stream, &mut sent, conn.output());
                break;
            }
            Status::Failed(_) => break,
            _ => {}
        }
        if input_end {
            break;
        }
    }
    let clean_end = conn.end_of_input().is_ok();
    let retried = sent.windows(32).any(|w| w == crate::server::HELLO_RETRY_REQUEST_RANDOM);
    Seen { status, echoed, clean_end, retried }
}

fn client(port: u16, suites: &str, groups: &str) -> Child {
    Command::new("openssl")
        .args(["s_client", "-connect", &format!("127.0.0.1:{port}"), "-tls1_3"])
        .args(["-ciphersuites", suites, "-groups", groups])
        .args(["-alpn", "h2,http/1.1", "-servername", "localhost", "-msg"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("openssl starts")
}

#[test]
fn openssl_s_client_completes_the_handshake_and_gets_its_line_back() {
    live(CHACHA20, "X25519", false);
}

#[test]
fn openssl_s_client_that_has_only_aes_128_gcm_completes_the_handshake_and_gets_its_line_back() {
    live(AES_128, "X25519", false);
}

#[test]
fn openssl_s_client_that_has_only_aes_128_gcm_answers_the_hello_retry_request() {
    live(AES_128, "P-256:X25519", true);
}

/// The only suite with SHA-384: OpenSSL has to come to the same transcript hashes, secrets and `Finished` as we do.
#[test]
fn openssl_s_client_that_has_only_aes_256_gcm_completes_the_handshake_and_gets_its_line_back() {
    live(AES_256, "X25519", false);
}

/// The `message_hash` of the retry is 48 bytes long.
#[test]
fn openssl_s_client_that_has_only_aes_256_gcm_answers_the_hello_retry_request() {
    live(AES_256, "P-256:X25519", true);
}

/// The client lists AES first and has both: the server takes ChaCha20.
#[test]
fn openssl_s_client_that_prefers_aes_gets_chacha20() {
    live("TLS_AES_256_GCM_SHA384:TLS_AES_128_GCM_SHA256:TLS_CHACHA20_POLY1305_SHA256", "X25519", false);
}

/// With `-groups P-256:X25519` OpenSSL sends a share for P-256 only, so the server has to ask for X25519: a real
/// client that is made to answer a HelloRetryRequest (section 4.2.4), with the transcript of section 4.4.1.
#[test]
fn openssl_s_client_that_sends_a_p256_share_first_answers_the_hello_retry_request() {
    live(CHACHA20, "P-256:X25519", true);
}

/// `suites` is the client's list. The server has to take ChaCha20 if it is there.
fn live(suites: &str, groups: &str, retry: bool) {
    if !openssl_is_usable() {
        return;
    }
    let name = format!("rattle-tls-live-{}-{retry}-{}", std::process::id(), suites.replace(':', "-"));
    let folder = Folder(std::env::temp_dir().join(name));
    std::fs::create_dir_all(&folder.0).unwrap();
    let key_path = folder.0.join("key.der");
    let cert_path = folder.0.join("cert.der");
    let (key_arg, cert_arg) = (key_path.to_str().unwrap(), cert_path.to_str().unwrap());
    let key = openssl(&["ecparam", "-name", "prime256v1", "-genkey", "-noout", "-outform", "DER"]);
    let key = key.expect("OpenSSL makes a P-256 key");
    std::fs::write(&key_path, &key).unwrap();
    let made = openssl(&[
        "req",
        "-new",
        "-x509",
        "-key",
        key_arg,
        "-keyform",
        "DER",
        "-subj",
        "/CN=localhost",
        "-days",
        "1",
        "-outform",
        "DER",
        "-out",
        cert_arg,
    ]);
    assert!(made.is_some(), "openssl made no certificate");
    // SEC1 ECPrivateKey: SEQUENCE { version 1, OCTET STRING (32 bytes of scalar), ... }.
    assert_eq!(key[..7], [0x30, 0x77, 0x02, 0x01, 0x01, 0x04, 0x20], "an unexpected key encoding");
    let scalar: [u8; 32] = key[7..39].try_into().unwrap();
    let signing = crypto::p256::SigningKey::from_bytes(&scalar).expect("a usable key");
    let config = Arc::new(ServerConfig {
        chain: vec![std::fs::read(&cert_path).unwrap()],
        alpn: vec![b"h2".to_vec()],
        signer: Box::new(EcdsaP256(signing)),
        limits: Limits::default(),
    });

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = thread::spawn(move || serve(listener, config));
    let mut child = client(port, suites, groups);
    let mut stdin = child.stdin.take().unwrap();
    let (lines, heard) = mpsc::channel();
    let stdout = child.stdout.take().unwrap();
    thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if lines.send(line).is_err() {
                break;
            }
        }
    });
    let started = Instant::now();
    let mut transcript = Vec::new();
    // Reads what OpenSSL prints until a line passes `wanted`; false when none came in time.
    let mut until = |wanted: &dyn Fn(&str) -> bool| {
        while started.elapsed() < LIMIT {
            match heard.recv_timeout(Duration::from_millis(200)) {
                Ok(heard_line) => {
                    let found = wanted(heard_line.trim_end());
                    transcript.push(heard_line);
                    if found {
                        return true;
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
        false
    };
    // A line goes in, the echo of it comes out. `k` asks OpenSSL for a KeyUpdate that wants no answer, `K` for one
    // that wants one. OpenSSL takes a command only when it is alone in one read of its input, so the next line goes
    // in once `-msg` has shown the KeyUpdate, and goes under the new keys.
    let mut lost = None;
    for (command, line) in [(None, "hello rattle"), (Some("k"), "second line"), (Some("K"), "third line")] {
        if let Some(command) = command {
            stdin.write_all(format!("{command}\n").as_bytes()).unwrap();
            stdin.flush().unwrap();
            if !until(&|heard| heard.starts_with(">>>") && heard.contains("KeyUpdate")) {
                lost = Some(command);
                break;
            }
        }
        stdin.write_all(format!("{line}\n").as_bytes()).unwrap();
        stdin.flush().unwrap();
        if !until(&|heard| heard == line) {
            lost = Some(line);
            break;
        }
    }
    drop(stdin);
    let seen = server.join().expect("the server thread ends");
    let _ = child.kill();
    let _ = child.wait();
    let shown = transcript.join("\n");
    assert_eq!(lost, None, "no answer to this line; openssl said:\n{shown}");
    let expected = if suites.contains(CHACHA20) { CHACHA20 } else { suites };
    assert!(shown.contains(&format!("Cipher is {expected}")), "{shown}");
    assert_eq!(seen.echoed, b"hello rattle\nsecond line\nthird line\n");
    // OpenSSL sent two KeyUpdate messages and got one back, for the one that asked (`-msg` shows them).
    let updates =
        |direction: &str| transcript.iter().filter(|l| l.starts_with(direction) && l.contains("KeyUpdate")).count();
    assert_eq!((updates(">>>"), updates("<<<")), (2, 1), "{shown}");
    assert_eq!(seen.status, Status::Connected { alpn: Some(b"h2".to_vec()), server_name: Some("localhost".into()) });
    assert!(seen.clean_end, "the client's close_notify did not come");
    assert_eq!(seen.retried, retry, "a HelloRetryRequest was {}expected", if retry { "" } else { "not " });
    assert!(shown.contains("X25519"), "the key exchange was not X25519:\n{shown}");
}
