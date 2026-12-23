//! Real workers: this test program itself, started again with the name of `the_worker_program`. The handler of
//! `/abort` ends its process as a panic ends one that Rattle built: at once, with no unwinding.

use crate::run::end_of;
use crate::{run, End, Settings};
use http::response::Response;
use http::router::Router;
use server::{Call, Handler};
use std::io::{ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::os::unix::process::ExitStatusExt;
use std::process::ExitStatus;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// The worker. In a plain run of the tests its standard input is no listener, and it does nothing.
#[test]
fn the_worker_program() {
    let Ok(listener) = server::inherited() else { return };
    // Whatever becomes of the test that started this one, it does not stay.
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_secs(30));
        std::process::exit(1);
    });
    let router = Router::new()
        .route("GET", "/pid", Box::new(|_: &Call| Response::text(200, &std::process::id().to_string())) as Handler)
        .route("GET", "/abort", Box::new(|_: &Call| -> Response { std::process::abort() }) as Handler);
    server::serve(listener, router).unwrap();
}

fn itself(workers: usize) -> Settings {
    let args = ["--exact", "tests::live::the_worker_program", "--test-threads=1"].map(Into::into).to_vec();
    Settings { program: std::env::current_exe().unwrap().into(), args, workers }
}

/// Runs a supervisor of `settings` while `test` asks its port, then stops it.
fn supervised(settings: &Settings, test: impl FnOnce(SocketAddr)) {
    /// Also when `test` panics: the scope waits for the supervisor.
    struct Stop<'a>(&'a AtomicBool);
    impl Drop for Stop<'_> {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let stop = AtomicBool::new(false);
    std::thread::scope(|scope| {
        let supervisor = scope.spawn(|| run(&listener, settings, &stop));
        let stopping = Stop(&stop);
        test(address);
        drop(stopping);
        supervisor.join().unwrap().unwrap();
    });
}

fn connect(address: SocketAddr) -> TcpStream {
    let stream = TcpStream::connect(address).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    stream
}

/// Asks for `path` on a connection that stays open. The body, or None when the connection ended with no byte.
fn ask(stream: &mut TcpStream, path: &str) -> Option<String> {
    write!(stream, "GET {path} HTTP/1.1\r\nHost: x\r\n\r\n").ok()?;
    let mut answer = Vec::new();
    let mut byte = [0];
    let length = loop {
        match stream.read(&mut byte) {
            Ok(0) => break None,
            Err(error) if error.kind() == ErrorKind::ConnectionReset => break None,
            Err(error) => panic!("{path}: {error}"),
            Ok(_) => answer.push(byte[0]),
        }
        if answer.ends_with(b"\r\n\r\n") {
            let head = String::from_utf8(answer.clone()).unwrap().to_ascii_lowercase();
            assert!(head.starts_with("http/1.1 200 "), "{head}");
            break Some(head.split("content-length: ").nth(1).unwrap().split("\r\n").next().unwrap().parse().unwrap());
        }
    };
    let Some(length) = length else {
        assert!(answer.is_empty(), "a cut answer: {answer:?}");
        return None;
    };
    let mut body: Vec<u8> = vec![0; length];
    stream.read_exact(&mut body).unwrap();
    Some(String::from_utf8(body).unwrap())
}

#[test]
fn a_worker_that_aborts_is_replaced_and_no_new_connection_is_refused() {
    supervised(&itself(1), |address| {
        let mut last = ask(&mut connect(address), "/pid").unwrap();
        for _ in 0..4 {
            // The request that kills the worker gets no answer. (That is what is still missing.)
            assert_eq!(ask(&mut connect(address), "/abort"), None);
            // At once, while no worker lives: the connection waits, and the next worker answers it.
            let now = ask(&mut connect(address), "/pid").expect("answered by the next worker");
            assert_ne!(now, last);
            last = now;
        }
    });
}

#[test]
fn a_worker_that_aborts_takes_its_own_connections_and_leaves_the_other_worker_alone() {
    supervised(&itself(2), |address| {
        // Connections that stay open, until both workers have one, and one of them two.
        let mut open: Vec<(String, TcpStream)> = Vec::new();
        let doomed = loop {
            assert!(open.len() < 200, "one worker took every connection");
            let mut stream = connect(address);
            let pid = ask(&mut stream, "/pid").unwrap();
            open.push((pid, stream));
            let of = |pid: &str| open.iter().filter(|(it, _)| it == pid).count();
            let twice = open.iter().map(|(pid, _)| pid).find(|pid| of(pid) >= 2 && of(pid) < open.len());
            if let Some(pid) = twice {
                break pid.clone();
            }
        };
        let at = open.iter().position(|(pid, _)| *pid == doomed).unwrap();
        assert_eq!(ask(&mut open.remove(at).1, "/abort"), None);
        for (pid, mut stream) in open {
            assert_eq!(ask(&mut stream, "/pid"), (pid != doomed).then_some(pid));
        }
    });
}

fn shell(script: &str) -> Settings {
    Settings { program: "sh".into(), args: vec!["-c".into(), script.into()], workers: 1 }
}

#[test]
fn a_worker_that_ends_well_is_not_replaced_and_one_that_never_starts_is_given_up() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let never = AtomicBool::new(false);
    let run = |settings: &Settings| run(&listener, settings, &never);
    run(&shell("exit 0")).unwrap();
    let error = run(&shell("exit 3")).unwrap_err().to_string();
    assert!(error.contains("does not start (exit status: 3)"), "{error}");
    let missing = Settings { program: "/no/such/program".into(), args: Vec::new(), workers: 1 };
    assert_eq!(run(&missing).unwrap_err().kind(), ErrorKind::NotFound);
    for workers in [0, crate::MAX_WORKERS + 1] {
        assert_eq!(run(&Settings { workers, ..shell("exit 0") }).unwrap_err().kind(), ErrorKind::InvalidInput);
    }
}

#[test]
fn a_signal_is_a_kill_and_a_status_is_not() {
    let end = |raw| end_of(ExitStatus::from_raw(raw));
    // As wait(2) has them: a status in the second byte, a signal in the first, and 128 more with a core dump.
    assert_eq!([end(0), end(3 << 8), end(6), end(128 + 5)], [End::Status(0), End::Status(3), End::Killed, End::Killed]);
}

#[test]
fn a_stop_kills_the_workers() {
    let mut address = None;
    let mut open = None;
    supervised(&itself(1), |at| {
        let mut stream = connect(at);
        ask(&mut stream, "/pid").unwrap();
        (address, open) = (Some(at), Some(stream));
    });
    // The worker is gone with its connection, and nothing holds the port.
    assert_eq!(ask(&mut open.unwrap(), "/pid"), None);
    let since = Instant::now();
    while TcpStream::connect(address.unwrap()).is_ok() {
        assert!(since.elapsed() < Duration::from_secs(10), "a worker still listens");
    }
}
