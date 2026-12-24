//! A WebSocket upgrade over TLS (`wss`, the server side): a route answers `101` and the stream that it is handed is
//! the `TlsStream`. The client is `openssl s_client` as a bare TLS pipe, with the WebSocket client of `ws` on top, so
//! that nothing in this repository made both ends. Where `openssl` is not installed the tests print why and pass.

use super::*;
use std::process::ChildStdin;
use std::process::ChildStdout;
use std::sync::Mutex;
use ws::blocking::Socket;
use ws::close::CloseCode;
use ws::connection::Connection;
use ws::decode::{Limits, Message};
use ws::handshake::{accept, Opening};

/// `GET /echo` switches to a WebSocket that sends each message back until the client closes; `GET /hi` is plain.
fn router() -> Router<Handler> {
    let echo = |call: &Call| match accept(call.request, &[]) {
        Ok(handshake) => handshake.response().switching(|stream, early| {
            let mut socket = Socket::new(stream, Connection::server(Limits::new(1 << 22)), early);
            while let Ok(Some(message)) = socket.recv() {
                let sent = match message {
                    Message::Text(text) => socket.send_text(&text),
                    Message::Binary(data) => socket.send_binary(&data),
                };
                if sent.is_err() {
                    return;
                }
            }
        }),
        Err(_) => Response::text(400, "not a websocket"),
    };
    Router::new()
        .route("GET", "/echo", Box::new(echo) as Handler)
        .route("GET", "/hi", Box::new(|_: &Call| Response::text(200, "hi")) as Handler)
}

fn start(pki: &Pki) -> Up {
    let tls = Tls::from_pem_files(&pki.chain, &pki.key).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let running = server(listener, tls).unwrap();
    let stopper = running.stopper();
    Up { address, stopper, served: std::thread::spawn(move || running.serve(router())), calls: Arc::new(AtomicUsize::new(0)) }
}

/// The two ends of a pipe to `openssl s_client`: what is written goes to the server, what is read comes from it.
struct Pipe {
    to: ChildStdin,
    from: ChildStdout,
}

impl Read for Pipe {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.from.read(buf)
    }
}

impl Write for Pipe {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.to.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.to.flush()
    }
}

/// `openssl s_client` connected to `port`, killed after `LIMIT` whatever happens (a hung test must not hang the run).
fn tls_pipe(pki: &Pki, port: u16) -> (Pipe, Arc<Mutex<Child>>) {
    let mut child = Command::new("openssl")
        .args(["s_client", "-quiet", "-connect", &format!("127.0.0.1:{port}"), "-servername", "localhost", "-CAfile"])
        .arg(&pki.ca)
        .args(["-verify_return_error", "-verify_hostname", "localhost", "-tls1_3"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("openssl s_client starts");
    let pipe = Pipe { to: child.stdin.take().unwrap(), from: child.stdout.take().unwrap() };
    let child = Arc::new(Mutex::new(child));
    let watched = Arc::clone(&child);
    std::thread::spawn(move || {
        std::thread::sleep(LIMIT);
        let _ = watched.lock().unwrap().kill();
    });
    (pipe, child)
}

/// The upgrade of RFC 6455 over `pipe`: the head of the answer, and a WebSocket client on top of the pipe.
fn upgrade(mut pipe: Pipe, port: u16, target: &str) -> (u16, Option<Socket<Pipe>>) {
    let opening = Opening::new([7; 16], &[]).unwrap();
    pipe.write_all(&opening.request(&format!("localhost:{port}"), target, &[]).unwrap()).unwrap();
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        let mut byte = [0u8];
        if pipe.read(&mut byte).unwrap() == 0 {
            panic!("the answer ended inside its head: {}", String::from_utf8_lossy(&head));
        }
        head.push(byte[0]);
    }
    let text = String::from_utf8(head).unwrap();
    let status: u16 = text.split(' ').nth(1).unwrap().parse().unwrap();
    let headers: Vec<(String, String)> =
        text.lines().skip(1).filter_map(|line| line.split_once(':')).map(|(n, v)| (n.trim().to_string(), v.trim().to_string())).collect();
    if status != 101 {
        return (status, None);
    }
    assert_eq!(opening.check(status, &headers), Ok(None), "{text}");
    let mut count = 0u32;
    let keys = Box::new(move || {
        count += 1;
        count.to_le_bytes()
    });
    (status, Some(Socket::new(pipe, Connection::client(Limits::new(1 << 22), keys), Vec::new())))
}

#[test]
fn a_websocket_upgrade_over_tls_echoes_text_and_a_large_binary_message_both_ways_and_closes_cleanly() {
    if !installed("openssl") {
        return;
    }
    let Some(pki) = pki() else { return };
    let running = start(&pki);
    let port = running.address.port();
    let (pipe, child) = tls_pipe(&pki, port);
    let (status, socket) = upgrade(pipe, port, "/echo");
    assert_eq!(status, 101);
    let mut socket = socket.unwrap();
    socket.send_text("hello over tls").unwrap();
    assert_eq!(socket.recv().unwrap(), Some(Message::Text("hello over tls".into())));
    socket.send_text("grüße \u{1F980}").unwrap();
    assert_eq!(socket.recv().unwrap(), Some(Message::Text("grüße \u{1F980}".into())));
    // 300,000 bytes are about 19 TLS records each way, and the same bytes come back
    let data: Vec<u8> = (0..300_000u32).map(|i| (i % 251) as u8 ^ (i / 4093) as u8).collect();
    socket.send_binary(&data).unwrap();
    assert!(socket.recv().unwrap() == Some(Message::Binary(data)), "the large message came back different");
    // an empty message, and one more after it: the stream is still in step
    socket.send_binary(&[]).unwrap();
    assert_eq!(socket.recv().unwrap(), Some(Message::Binary(Vec::new())));
    socket.send_text("last").unwrap();
    assert_eq!(socket.recv().unwrap(), Some(Message::Text("last".into())));
    // the closing handshake of the WebSocket (that the connection then ends with a `close_notify` is the test of
    // the stream's end, above)
    socket.close(CloseCode::NORMAL, "").unwrap();
    drop(socket);
    let _ = child.lock().unwrap().wait();
    let report = running.stop();
    assert_eq!(report.cut_off, 0);
}

#[test]
fn a_route_that_does_not_switch_answers_over_tls_and_the_connection_is_plain_http() {
    if !installed("openssl") {
        return;
    }
    let Some(pki) = pki() else { return };
    let running = start(&pki);
    let port = running.address.port();
    // `/hi` answers 200 to an upgrade request: that is no switch, and the connection stays plain HTTP
    let (pipe, child) = tls_pipe(&pki, port);
    let (status, socket) = upgrade(pipe, port, "/hi");
    assert_eq!(status, 200);
    assert!(socket.is_none());
    let _ = child.lock().unwrap().kill();
    let _ = child.lock().unwrap().wait();
    running.stop();
}

#[test]
fn a_switched_connection_over_tls_waits_for_a_silent_client_until_a_stop_cuts_it_at_its_deadline() {
    if !installed("openssl") {
        return;
    }
    let Some(pki) = pki() else { return };
    let running = start(&pki);
    let port = running.address.port();
    let (pipe, child) = tls_pipe(&pki, port);
    let (_, socket) = upgrade(pipe, port, "/echo");
    let mut socket = socket.unwrap();
    socket.send_text("up").unwrap();
    assert_eq!(socket.recv().unwrap(), Some(Message::Text("up".into())));
    // the client says nothing more, for longer than the 50 ms tick that the server reads with while it waits for a
    // request (a `101` takes that timeout off); the stop then does not wait for it for ever
    std::thread::sleep(Duration::from_millis(400));
    let begun = Instant::now();
    let report = running.stopper.stop(Duration::from_millis(300));
    running.served.join().unwrap().unwrap();
    assert_eq!(report.cut_off, 1);
    assert!(begun.elapsed() < Duration::from_secs(10), "{:?}", begun.elapsed());
    // the client sees the connection end (an `Ok(None)` or an error, not a wait for ever)
    assert!(!matches!(socket.recv(), Ok(Some(_))));
    drop(socket);
    let _ = child.lock().unwrap().wait();
}
