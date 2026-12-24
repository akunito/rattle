use super::{blocking, Connection, Limits, SocketError, MAX_MESSAGE};
use crate::{mount, HttpTransport, Socket, Transport, Value};
use http::response::Response;
use http::router::Router;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::Mutex;
use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq)]
struct Say {
    text: String,
    n: u32,
}
crate::wire_struct!(Say { text, n });

#[derive(Clone, Debug, PartialEq)]
struct Heard {
    text: String,
    n: u32,
    count: u32,
}
crate::wire_struct!(Heard { text, n, count });

/// How each run of `echo` ended, in order.
static ENDS: Mutex<Vec<String>> = Mutex::new(Vec::new());
/// Held by each test, so that two never read `ENDS` at once.
static ONE: Mutex<()> = Mutex::new(());
/// How many runs of `guarded`'s body there were.
static GUARDED: Mutex<u32> = Mutex::new(0);

crate::socket_fn! {
    /// Answers each `Say` with what it heard and how many so far; `bye`
    /// makes it close first.
    fn echo(socket: Socket<Say, Heard>) {
        let mut count = 0;
        let end = loop {
            match socket.recv() {
                Ok(Some(say)) if say.text == "bye" => break match socket.close() {
                    Ok(()) => "it closed".to_string(),
                    Err(e) => format!("its close failed: {e}"),
                },
                Ok(Some(say)) => {
                    count += 1;
                    if let Err(e) = socket.send(&Heard { text: say.text, n: say.n, count }) {
                        break format!("send failed: {e}");
                    }
                }
                Ok(None) => break "the client closed".to_string(),
                Err(SocketError::Malformed(_)) => break "malformed".to_string(),
                Err(SocketError::Binary) => break "binary".to_string(),
                Err(SocketError::Io(e)) => break format!("io: {e}"),
            }
        };
        ENDS.lock().unwrap().push(end);
    }
}

crate::socket_fn! {
    fn guarded(socket: Socket<Value, Value>) {
        let _ = &socket;
        *GUARDED.lock().unwrap() += 1;
    }
}

/// Serves both functions on a free port while `run` talks to them.
fn with_server(run: impl FnOnce(&HttpTransport, SocketAddr)) {
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    ENDS.lock().unwrap().clear();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let server = server::Server::new(listener).unwrap();
    let stopper = server.stopper();
    let guarded = guarded::route().require(|_| Err::<(), _>(Response::text(401, "sign in first")));
    let router = mount(Router::new(), vec![echo::route(), guarded]);
    let serving = std::thread::spawn(move || server.serve(router));
    run(&HttpTransport::new(&format!("http://{address}")), address);
    stopper.stop(Duration::from_secs(5));
    serving.join().unwrap().unwrap();
}

/// How the body ended, once it has.
fn ended() -> String {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(10) {
        if let Some(end) = ENDS.lock().unwrap().first() {
            return end.clone();
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("the body did not end")
}

fn open(transport: &HttpTransport) -> Socket<Heard, Say> {
    let socket = echo::connect(transport).unwrap();
    socket.stream().set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    socket
}

#[test]
fn three_typed_messages_come_back_in_order() {
    with_server(|transport, _| {
        let mut socket = open(transport);
        let words = ["one", "two", "three"];
        for (n, text) in (1..).zip(words) {
            socket.send(&Say { text: text.into(), n }).unwrap();
        }
        for (n, text) in (1..).zip(words) {
            assert_eq!(socket.recv().unwrap(), Some(Heard { text: text.into(), n, count: n }));
        }
        socket.close().unwrap();
        assert_eq!(socket.recv().unwrap(), None);
        assert_eq!(ended(), "the client closed");
    });
}

#[test]
fn the_server_closing_or_the_client_dropping_closes_both_sides_cleanly() {
    with_server(|transport, _| {
        let mut socket = open(transport);
        socket.send(&Say { text: "bye".into(), n: 0 }).unwrap();
        assert_eq!(socket.recv().unwrap(), None, "the server's close ends the client's socket");
        assert_eq!(ended(), "it closed");
    });
    with_server(|transport, _| {
        let mut socket = open(transport);
        socket.send(&Say { text: "one".into(), n: 1 }).unwrap();
        assert_eq!(socket.recv().unwrap().map(|h| h.count), Some(1));
        drop(socket);
        assert_eq!(ended(), "the client closed", "a dropped socket sends its close");
    });
}

#[test]
fn a_message_of_another_type_or_binary_ends_the_socket_and_is_never_a_message() {
    with_server(|transport, _| {
        let mut socket = super::connect::<Value, Value>(transport, "echo").unwrap();
        socket.stream().set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        socket.send(&Value::String("not a Say".into())).unwrap();
        assert_eq!(socket.recv().unwrap(), None);
        assert_eq!(ended(), "malformed");
    });
    with_server(|transport, address| {
        let _ = transport;
        let mut raw = client::websocket::connect(&format!("ws://{address}/rpc/echo"), &[], &client::Options::default()).unwrap();
        raw.socket.get_ref().set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        raw.socket.send_binary(b"{}").unwrap();
        assert_eq!(raw.socket.recv().unwrap(), None);
        assert_eq!(ended(), "binary");
    });
}

/// Writes `request` on a new connection and reads the status code.
fn status_of(address: SocketAddr, request: &str) -> String {
    let mut stream = TcpStream::connect(address).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    stream.write_all(request.as_bytes()).unwrap();
    let mut answer = Vec::new();
    let _ = stream.read_to_end(&mut answer);
    String::from_utf8_lossy(&answer).split(' ').nth(1).unwrap_or("").to_string()
}

const HANDSHAKE: &str = "Host: h\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
    Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\nConnection: close\r\n";

#[test]
fn a_refused_socket_is_answered_before_any_handshake() {
    with_server(|transport, address| {
        let refused = guarded::connect(transport).err().unwrap();
        assert!(refused.contains("did not switch"), "{refused}");
        let get = |path: &str, extra: &str| status_of(address, &format!("GET {path} HTTP/1.1\r\n{HANDSHAKE}{extra}\r\n"));
        assert_eq!(get("/rpc/guarded", ""), "401");
        assert_eq!(*GUARDED.lock().unwrap(), 0, "the body never ran");
        assert_eq!(get("/rpc/echo", "Origin: http://evil.example\r\n"), "403");
        assert_eq!(get("/rpc/echo", "Sec-Fetch-Site: cross-site\r\n"), "403");
        let plain = status_of(address, "GET /rpc/echo HTTP/1.1\r\nHost: h\r\nConnection: close\r\n\r\n");
        assert_eq!(plain, "400");
        let post = status_of(address, "POST /rpc/echo HTTP/1.1\r\nHost: h\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        assert_eq!(post, "405");
        assert!(ENDS.lock().unwrap().is_empty());
    });
}

/// A server's end of a socket, and the raw connection to it.
fn pair() -> (Socket<u8, u8>, TcpStream) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let peer = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    peer.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    let (stream, _) = listener.accept().unwrap();
    let raw = blocking::Socket::new(Box::new(stream) as super::Stream, Connection::server(Limits::new(MAX_MESSAGE)), Vec::new());
    (Socket::from_raw(raw), peer)
}

/// Reads one close frame of a server: its code and its reason.
fn close_frame(peer: &mut TcpStream) -> (u16, String) {
    let mut head = [0u8; 4];
    peer.read_exact(&mut head).unwrap();
    assert_eq!(head[0], 0x88, "not a close frame: {head:02x?}");
    let mut reason = vec![0u8; usize::from(head[1]) - 2];
    peer.read_exact(&mut reason).unwrap();
    (u16::from_be_bytes([head[2], head[3]]), String::from_utf8(reason).unwrap())
}

#[test]
fn each_way_a_socket_ends_has_its_own_close_code() {
    // A message the socket cannot take: the peer is told which rule it broke, and so is the caller.
    for (opcode, payload, code, reason, want) in [
        (0x81, "x", 1007, "a message of the wrong type", "not JSON at byte 0: "),
        (0x81, "true", 1007, "a message of the wrong type", "expected a number"),
        (0x82, "7", 1003, "messages are JSON text", "binary"),
    ] {
        let (mut socket, mut peer) = pair();
        // Masked, as every frame of a client is; the mask is all zeros.
        peer.write_all(&[&[opcode, 0x80 | payload.len() as u8, 0, 0, 0, 0][..], payload.as_bytes()].concat()).unwrap();
        let reading = std::thread::spawn(move || match socket.recv() {
            Err(SocketError::Malformed(why)) => why,
            Err(SocketError::Binary) => "binary".to_string(),
            other => format!("{other:?}"),
        });
        assert_eq!(close_frame(&mut peer), (code, reason.to_string()), "{payload}");
        drop(peer);
        let why = reading.join().unwrap();
        assert!(why.starts_with(want), "{payload}: {why}");
    }
    let (mut socket, mut peer) = pair();
    let closing = std::thread::spawn(move || {
        let _ = socket.close();
    });
    assert_eq!(close_frame(&mut peer), (1000, String::new()), "closed by its owner");
    drop(peer);
    closing.join().unwrap();
    let (socket, mut peer) = pair();
    let dropping = std::thread::spawn(move || drop(socket));
    assert_eq!(close_frame(&mut peer), (1001, String::new()), "dropped by its owner");
    drop(peer);
    dropping.join().unwrap();
}

#[test]
fn the_handshake_sends_the_cookies_of_the_transport_in_one_field() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let transport = HttpTransport::new(&format!("http://{}", listener.local_addr().unwrap()));
    // Answers three handshakes with a plain 200 and two posts with a cookie each.
    let server = std::thread::spawn(move || {
        ["", "a=1", "", "b=2", ""].map(|cookie| {
            let (mut stream, _) = listener.accept().unwrap();
            stream.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
            let mut head = Vec::new();
            while !head.ends_with(b"\r\n\r\n") {
                let mut byte = [0u8];
                stream.read_exact(&mut byte).unwrap();
                head.push(byte[0]);
            }
            let field = if cookie.is_empty() { String::new() } else { format!("Set-Cookie: {cookie}\r\n") };
            write!(stream, "HTTP/1.1 200 OK\r\n{field}Content-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
            let head = String::from_utf8(head).unwrap();
            head.lines()
                .find_map(|line| line.to_ascii_lowercase().starts_with("cookie:").then(|| line[7..].trim().to_string()))
        })
    });
    let refused = || assert!(echo::connect(&transport).is_err());
    let post = || assert_eq!(transport.post("/", "text/plain", Vec::new()).unwrap().status, 200);
    refused();
    post();
    refused();
    post();
    refused();
    let sent = server.join().unwrap();
    assert_eq!([&sent[0], &sent[2], &sent[4]], [&None, &Some("a=1".to_string()), &Some("a=1; b=2".to_string())]);
}

#[test]
fn another_version_of_the_protocol_is_told_the_one_spoken() {
    let fields = [
        ("host", "h"),
        ("upgrade", "websocket"),
        ("connection", "Upgrade"),
        ("sec-websocket-key", "dGhlIHNhbXBsZSBub25jZQ=="),
        ("sec-websocket-version", "8"),
    ];
    let request = http::request::Request {
        method: "GET".into(),
        path: crate::path("echo"),
        query: None,
        version: (1, 1),
        headers: fields.map(|(n, v)| (n.to_string(), v.to_string())).to_vec(),
    };
    let response = echo::route().answer(&server::Call { request: &request, params: Vec::new(), body: b"", peer: None });
    assert_eq!((response.status, response.body.as_slice()), (426, &b"this server speaks WebSocket version 13"[..]));
    let field =
        |name: &str| response.headers().iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str());
    assert_eq!((field("sec-websocket-version"), field("upgrade")), (Some("13"), Some("websocket")));
}
