use crate::{id, Live, MAX_MESSAGE};
use client::websocket::{connect, connect_with};
use client::Options;
use http::router::Router;
use json::Value;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::thread;
use std::time::Duration;
use ui::diff::{apply, Patch};
use ui::element::{Element, Node};
use ui_state::events::{Control, Event};
use ui_state::runtime::{App, Outbox};
use ws::blocking::Socket;
use ws::decode::Message;

struct Counter;

enum Msg {
    Add,
    Boom,
}

impl App for Counter {
    type State = u32;
    type Msg = Msg;

    fn update(count: &mut u32, msg: Msg, _: &mut Outbox<Msg>) {
        match msg {
            Msg::Add => *count += 1,
            Msg::Boom => panic!("the handler failed"),
        }
    }

    fn view(count: &u32) -> Element {
        let button = |on: &str, label: &str| {
            Element::node(Node::new("button").unwrap().attr("data-on-click", on).unwrap().child(Element::text(label)).unwrap())
        };
        let shown = Element::node(Node::new("span").unwrap().child(Element::text(&count.to_string())).unwrap());
        Element::node(Node::new("div").unwrap().with_children([button("add", "+"), shown, button("boom", "!")]).unwrap())
    }

    fn message(name: &str) -> Option<Msg> {
        match name {
            "add" => Some(Msg::Add),
            "boom" => Some(Msg::Boom),
            _ => None,
        }
    }
}

const ADD: [usize; 1] = [0];
const BOOM: [usize; 1] = [2];

fn serve(live: Live<Counter>) -> (String, Arc<Live<Counter>>) {
    serve_app(live)
}

fn serve_app<A: App<State = u32> + 'static>(live: Live<A>) -> (String, Arc<Live<A>>) {
    let live = Arc::new(live);
    let router = Router::new().route("GET", "/live", live.handler());
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap().to_string();
    thread::spawn(move || server::serve(listener, router));
    (address, live)
}

/// A browser, as far as the wire goes: its session, the `seq` it saw and
/// the tree it shows, kept by applying each frame as `live.js` does.
struct Browser {
    socket: Socket<Box<dyn http::response::Wire>>,
    session: String,
    seq: u32,
    shown: Element,
}

impl Browser {
    fn open(address: &str, session: Option<&str>) -> Browser {
        let mut socket = connect(&format!("ws://{address}/live"), &[], &Options::default()).unwrap().socket;
        socket.get_ref().set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        let hello = match session {
            Some(id) => format!(r#"{{"session":"{id}"}}"#),
            None => "{}".to_owned(),
        };
        socket.send_text(&hello).unwrap();
        let mut browser = Browser { socket, session: String::new(), seq: u32::MAX, shown: Element::text("") };
        let frame = browser.next().expect("the first frame");
        browser.session = frame.get("session").and_then(Value::as_str).expect("a session").to_owned();
        browser
    }

    /// Reads one frame and applies it; `None` once the server has closed.
    fn next(&mut self) -> Option<Value> {
        let Ok(Some(Message::Text(text))) = self.socket.recv() else { return None };
        let frame = json::decode(&text).unwrap();
        self.seq = frame.get("seq").and_then(Value::as_f64).unwrap() as u32;
        match (frame.get("tree"), frame.get("patches")) {
            (Some(tree), None) => self.shown = element(tree),
            (None, Some(Value::Array(patches))) => apply(&mut self.shown, &patches.iter().map(patch).collect::<Vec<_>>()).unwrap(),
            _ => panic!("a frame with neither a tree nor patches: {text}"),
        }
        Some(frame)
    }

    /// Clicks the element at `path`, saying the `seq` it saw.
    fn click_as_of(&mut self, path: &[usize], seq: u32) -> Option<Value> {
        let mut bytes = seq.to_le_bytes().to_vec();
        for word in [0, path.len() as u32].into_iter().chain(path.iter().map(|&i| i as u32)) {
            bytes.extend_from_slice(&word.to_le_bytes());
        }
        bytes.extend_from_slice(&[0; 8]);
        self.socket.send_binary(&bytes).ok()?;
        self.next()
    }

    fn click(&mut self, path: &[usize]) -> Option<Value> {
        self.click_as_of(path, self.seq)
    }
}

fn element(value: &Value) -> Element {
    match value {
        Value::String(text) => Element::text(text),
        Value::Array(parts) => {
            let [Value::String(tag), Value::Object(attrs), Value::Array(children)] = &parts[..] else { panic!("not a node") };
            let mut node = Node::new(tag).unwrap();
            for (name, value) in attrs {
                node = node.attr(name, value.as_str().unwrap()).unwrap();
            }
            Element::node(node.with_children(children.iter().map(element)).unwrap())
        }
        _ => panic!("not a tree"),
    }
}

fn patch(value: &Value) -> Patch {
    let Value::Array(parts) = value else { panic!("not a patch") };
    let number = |v: &Value| v.as_f64().unwrap() as usize;
    let path = match &parts[1] {
        Value::Array(steps) => steps.iter().map(number).collect(),
        _ => panic!("not a path"),
    };
    let attrs = |v: &Value| match v {
        Value::Object(attrs) => attrs.iter().map(|(k, v)| (k.clone(), v.as_str().unwrap().to_owned())).collect(),
        _ => panic!("not attributes"),
    };
    match parts[0].as_str().unwrap() {
        "replace" => Patch::Replace { path, with: element(&parts[2]) },
        "text" => Patch::SetText { path, text: parts[2].as_str().unwrap().to_owned() },
        "attrs" => Patch::SetAttrs { path, attrs: attrs(&parts[2]) },
        "insert" => Patch::Insert { path, index: number(&parts[2]), child: element(&parts[3]) },
        "remove" => Patch::Remove { path, index: number(&parts[2]) },
        "move" => Patch::Move { path, from: number(&parts[2]), to: number(&parts[3]) },
        other => panic!("unknown patch {other}"),
    }
}

#[test]
fn a_counter_survives_a_dropped_socket_and_resyncs() {
    let (address, live) = serve(Live::new(|| 0));
    let mut browser = Browser::open(&address, None);
    assert_eq!(browser.shown, Counter::view(&0));
    for _ in 0..2 {
        let frame = browser.click(&ADD).unwrap();
        assert!(frame.get("patches").is_some(), "an event in step gets patches");
    }
    assert_eq!(browser.shown, Counter::view(&2));
    let session = browser.session.clone();
    // Dropped: no close frame, as when a network goes away.
    drop(browser);
    let mut again = Browser::open(&address, Some(&session));
    assert_eq!(again.session, session);
    assert_eq!(again.shown, Counter::view(&2), "the whole view of the state it left");
    again.click(&ADD).unwrap();
    assert_eq!(again.shown, Counter::view(&3));
    assert_eq!(live.sessions(), 1);
}

#[test]
fn a_stale_event_gets_the_whole_tree_and_does_not_run() {
    let (address, _live) = serve(Live::new(|| 0));
    let mut browser = Browser::open(&address, None);
    let first = browser.seq;
    browser.click(&ADD).unwrap();
    let frame = browser.click_as_of(&ADD, first).unwrap();
    assert!(frame.get("tree").is_some(), "a stale event gets the tree");
    assert_eq!(browser.shown, Counter::view(&1), "and is not run");
    browser.click(&ADD).unwrap();
    assert_eq!(browser.shown, Counter::view(&2));
    let frame = browser.click_as_of(&ADD, first + 1).unwrap();
    assert!(frame.get("tree").is_some(), "one frame behind is stale, however many came before");
    assert_eq!(browser.shown, Counter::view(&2));
}

#[test]
fn an_unknown_or_expired_session_gets_a_new_one() {
    let (address, _live) = serve(Live::new(|| 0));
    let made_up = "0123456789abcdef0123456789abcdef";
    let browser = Browser::open(&address, Some(made_up));
    assert_ne!(browser.session, made_up);
    assert_eq!(browser.shown, Counter::view(&0));

    let (address, live) = serve(Live::new(|| 0).limits(Duration::ZERO, 10));
    let mut browser = Browser::open(&address, None);
    browser.click(&ADD).unwrap();
    let session = browser.session.clone();
    drop(browser);
    thread::sleep(Duration::from_millis(200));
    let again = Browser::open(&address, Some(&session));
    assert_ne!(again.session, session, "an expired session is not given back");
    assert_eq!(again.shown, Counter::view(&0));
    assert_eq!(live.sessions(), 1, "the expired one is gone");
}

#[test]
fn a_second_connection_takes_the_session_over() {
    let (address, _live) = serve(Live::new(|| 0));
    let mut first = Browser::open(&address, None);
    let mut second = Browser::open(&address, Some(&first.session.clone()));
    assert_eq!(first.click(&ADD), None, "the first connection is closed");
    second.click(&ADD).unwrap();
    assert_eq!(second.shown, Counter::view(&1), "and its click never ran");
}

#[test]
fn a_handler_that_panics_ends_only_its_session() {
    let (address, live) = serve(Live::new(|| 0));
    let mut other = Browser::open(&address, None);
    let mut browser = Browser::open(&address, None);
    browser.click(&ADD).unwrap();
    assert_eq!(browser.click(&BOOM), None, "the session ends");
    assert_eq!(live.sessions(), 1);
    other.click(&ADD).unwrap();
    assert_eq!(other.shown, Counter::view(&1));
}

#[test]
fn another_site_cannot_open_the_socket_and_sessions_are_capped() {
    let (address, _live) = serve(Live::new(|| 0).limits(Duration::from_secs(60), 1));
    let url = format!("ws://{address}/live");
    let elsewhere = connect_with(&url, &[], &[("origin", "http://evil.example")], &Options::default());
    assert!(elsewhere.is_err(), "a page of another site is refused");
    let here = format!("http://{address}");
    let _browser = Browser::open(&address, None);
    let mut full = connect_with(&url, &[], &[("origin", &here)], &Options::default()).unwrap().socket;
    full.send_text("{}").unwrap();
    assert_eq!(full.recv().ok().flatten(), None, "no room for a second session");
}

#[test]
fn the_client_imports_only_what_the_renderer_it_is_served_with_exports() {
    let wanted = |text: &str, from: &str| -> Vec<String> {
        let list = text.split(from).nth(1).and_then(|rest| rest.split('}').next()).expect(from);
        list.split(',').map(|name| name.trim().to_string()).collect()
    };
    let imported = wanted(crate::CLIENT, "import {");
    let exported = wanted(crate::UI, "\nexport {");
    assert!(imported.len() >= 5, "{imported:?}");
    for name in &imported {
        assert!(exported.contains(name), "live.js imports {name}, which ui.js does not export: {exported:?}");
    }
    assert!(crate::CLIENT.contains("from \"./ui.js\""));
}

/// An app with a listener that answers for the browser, and one that never
/// settles.
struct Odd;

struct Again;

impl App for Odd {
    type State = u32;
    type Msg = Again;

    fn update(count: &mut u32, _: Again, send: &mut Outbox<Again>) {
        *count += 1;
        send.send(Again);
    }

    fn view(count: &u32) -> Element {
        let button = |on: &str| Element::node(Node::new("button").unwrap().attr("data-on-click", on).unwrap());
        let shown = Element::node(Node::new("span").unwrap().child(Element::text(&count.to_string())).unwrap());
        Element::node(Node::new("div").unwrap().with_children([button("stop"), button("prevent"), button("again"), shown]).unwrap())
    }

    fn message(_: &str) -> Option<Again> {
        Some(Again)
    }

    fn on_event(count: &mut u32, name: &str, _: Event<'_>, control: &mut Control, send: &mut Outbox<Again>) {
        match name {
            "stop" => control.stop_propagation(),
            "prevent" => control.prevent_default(),
            _ => Odd::update(count, Again, send),
        }
    }
}

#[test]
fn a_frame_says_whether_the_handler_stopped_or_prevented_the_event() {
    let (address, _live) = serve_app::<Odd>(Live::new(|| 0));
    let mut browser = Browser::open(&address, None);
    for (path, stop, prevent) in [([0], true, false), ([1], false, true)] {
        let frame = browser.click(&path).unwrap();
        assert_eq!(frame.get("stop"), Some(&Value::Bool(stop)));
        assert_eq!(frame.get("prevent"), Some(&Value::Bool(prevent)));
    }
}

#[test]
fn an_event_that_never_settles_gets_the_whole_tree_and_the_session_goes_on() {
    let (address, live) = serve_app::<Odd>(Live::new(|| 0));
    let mut browser = Browser::open(&address, None);
    let before = browser.seq;
    let frame = browser.click(&[2]).unwrap();
    assert!(frame.get("tree").is_some());
    assert_eq!(browser.seq, before + 1);
    assert_eq!(browser.shown, Odd::view(&0), "the tree that was shown");
    assert!(browser.click(&[0]).unwrap().get("patches").is_some(), "the next event is in step");
    assert_eq!(live.sessions(), 1);
}

#[test]
fn an_id_is_32_lowercase_hex_digits_and_no_two_are_the_same() {
    let ids: std::collections::HashSet<String> = (0..200).map(|_| id::new()).collect();
    assert_eq!(ids.len(), 200);
    assert!(ids.iter().all(|id| id::is_id(id)), "{ids:?}");
    let good = "0123456789abcdef0123456789abcdef";
    assert!(id::is_id(good));
    for bad in ["", &good[1..], &format!("{good}0"), &good.to_uppercase(), &good.replace('f', "g"), &good.replace('0', "-")] {
        assert!(!id::is_id(bad), "{bad}");
    }
}

#[test]
fn a_message_that_is_no_event_changes_nothing() {
    let (address, _live) = serve(Live::new(|| 0));
    let mut browser = Browser::open(&address, None);
    browser.socket.send_text("add").unwrap();
    browser.socket.send_binary(&[0, 0, 0]).unwrap();
    // The right seq, then an event of a kind that does not exist.
    browser.socket.send_binary(&[0, 0, 0, 0, 99, 0, 0, 0, 0, 0, 0, 0]).unwrap();
    assert!(browser.click(&ADD).unwrap().get("patches").is_some(), "the next event is answered, and only it");
    assert_eq!(browser.shown, Counter::view(&1));
}

#[test]
fn a_message_past_the_limit_ends_the_connection_and_one_at_it_does_not() {
    let (address, _live) = serve(Live::new(|| 0));
    let mut browser = Browser::open(&address, None);
    // Of an unknown kind, so it is read and ignored.
    browser.socket.send_binary(&vec![0xff; MAX_MESSAGE]).unwrap();
    browser.click(&ADD).unwrap();
    assert_eq!(browser.shown, Counter::view(&1));
    let _ = browser.socket.send_binary(&vec![0xff; MAX_MESSAGE + 1]);
    assert_eq!(browser.click(&ADD), None);
}

#[test]
fn a_connection_that_lost_its_session_does_not_end_it_by_leaving() {
    // Nothing that was left is kept, so a session marked as left is gone at the next hello.
    let (address, live) = serve(Live::new(|| 0).limits(Duration::ZERO, 10));
    let first = Browser::open(&address, None);
    let mut second = Browser::open(&address, Some(&first.session));
    assert_eq!(second.session, first.session);
    drop(first);
    thread::sleep(Duration::from_millis(200));
    let _third = Browser::open(&address, None);
    assert_eq!(live.sessions(), 2);
    second.click(&ADD).unwrap();
    assert_eq!(second.shown, Counter::view(&1));
}

#[test]
fn a_session_that_came_back_is_kept_past_the_time_it_was_left_for() {
    let keep = Duration::from_secs(2);
    let (address, live) = serve(Live::new(|| 0).limits(keep, 10));
    let first = Browser::open(&address, None);
    let session = first.session.clone();
    drop(first);
    thread::sleep(Duration::from_millis(200));
    let mut back = Browser::open(&address, Some(&session));
    assert_eq!(back.session, session);
    thread::sleep(keep);
    let _other = Browser::open(&address, None);
    assert_eq!(live.sessions(), 2);
    back.click(&ADD).unwrap();
    assert_eq!(back.shown, Counter::view(&1));
}

#[test]
fn a_full_server_says_so_and_a_dropped_session_keeps_its_place() {
    let (address, _live) = serve(Live::new(|| 0).limits(Duration::from_secs(60), 1));
    let browser = Browser::open(&address, None);
    let session = browser.session.clone();
    drop(browser);
    thread::sleep(Duration::from_millis(200));
    let mut full = connect(&format!("ws://{address}/live"), &[], &Options::default()).unwrap().socket;
    full.get_ref().set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    full.send_text("{}").unwrap();
    // A close frame with code 1013, "try again later", and the reason.
    let mut frame = [0; 21];
    full.into_inner().read_exact(&mut frame).unwrap();
    assert_eq!(&frame, b"\x88\x13\x03\xf5too many sessions");
    assert_eq!(Browser::open(&address, Some(&session)).session, session);
}

#[test]
fn only_a_page_of_this_host_and_port_may_open_the_socket() {
    let (address, _live) = serve(Live::new(|| 0));
    let port = address.rsplit(':').next().unwrap();
    let opens = |origin: &str| connect_with(&format!("ws://{address}/live"), &[], &[("origin", origin)], &Options::default()).is_ok();
    assert!(opens(&format!("http://{address}")));
    assert!(opens(&format!("https://{address}")));
    for origin in ["null", "http://127.0.0.1", &address, &format!("ftp://{address}"), &format!("http://127.0.0.1.example:{port}")] {
        assert!(!opens(origin), "{origin}");
    }
}

#[test]
fn what_is_no_handshake_is_answered_with_its_reason() {
    let (address, _live) = serve(Live::new(|| 0));
    let status = |headers: &str| {
        let mut stream = TcpStream::connect(&address).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        write!(stream, "GET /live HTTP/1.1\r\nHost: {address}\r\n{headers}\r\n").unwrap();
        let mut start = [0; 12];
        stream.read_exact(&mut start).unwrap();
        String::from_utf8(start.to_vec()).unwrap()
    };
    let upgrade = "Connection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n";
    assert_eq!(status(""), "HTTP/1.1 400");
    assert_eq!(status(&format!("{upgrade}Sec-WebSocket-Version: 12\r\n")), "HTTP/1.1 426");
    assert_eq!(status(&format!("{upgrade}Sec-WebSocket-Version: 13\r\n")), "HTTP/1.1 101");
}
