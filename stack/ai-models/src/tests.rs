//! The properties the module docs claim, against a peer on a loopback socket
//! that sends answers recorded from vLLM (`recorded.rs`), and answers written
//! by hand where a real service would have to be broken or overloaded first.

mod recorded;

use crate::{Chat, Client, Error, Message, Role, Stop, Usage};
use client::Options;
use json::Value;
use recorded::{NO_SUCH_MODEL, STREAM, STREAM_LENGTH, WHOLE, WHOLE_LENGTH};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

const CAFE: &str = "A café is a small restaurant or shop where people can sit and enjoy coffee, tea, or other drinks and light meals.";

/// Accepts one connection, reads the request and lets `answer` write. Gives
/// back the request.
fn peer(answer: impl FnOnce(&mut TcpStream) + Send + 'static) -> (SocketAddr, JoinHandle<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let thread = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream.set_nodelay(true).unwrap();
        let mut request = Vec::new();
        let mut byte = [0u8; 1];
        while !request.ends_with(b"\r\n\r\n") {
            stream.read_exact(&mut byte).unwrap();
            request.push(byte[0]);
        }
        let head = String::from_utf8(request).unwrap();
        let length = head.split("Content-Length: ").nth(1).unwrap().split("\r\n").next().unwrap().parse().unwrap();
        let mut body = vec![0u8; length];
        stream.read_exact(&mut body).unwrap();
        answer(&mut stream);
        head + std::str::from_utf8(&body).unwrap()
    });
    (address, thread)
}

/// A peer that sends `script`, `step` bytes at a time, and hangs up.
fn sends(script: &str, step: usize) -> (SocketAddr, JoinHandle<String>) {
    let script = script.as_bytes().to_vec();
    peer(move |stream| {
        for piece in script.chunks(step) {
            // (a client that has seen enough hangs up first)
            if stream.write_all(piece).is_err() {
                break;
            }
        }
    })
}

fn client(address: SocketAddr) -> Client {
    Client::new(&format!("http://{address}/v1")).unwrap()
}

fn question() -> Chat {
    let messages = vec![Message::new(Role::System, "Answer in one short sentence."), Message::new(Role::User, "What is a \"café\"?")];
    Chat::new("granite", messages)
}

fn whole(script: &str) -> Result<crate::Answer, Error> {
    client(sends(script, usize::MAX).0).chat(&question())
}

/// The pieces of a stream, what ended it early, and what it knows at the end.
type Streamed = (Vec<String>, Option<Error>, Option<Stop>, Option<Usage>);

fn streamed(script: &str, step: usize) -> Streamed {
    collect(client(sends(script, step).0).stream(&question()).unwrap())
}

fn collect(mut stream: crate::Stream) -> Streamed {
    let mut pieces = Vec::new();
    let mut failed = None;
    for piece in &mut stream {
        match piece {
            Ok(text) => {
                assert_eq!(failed, None, "a piece after an error");
                pieces.push(text);
            }
            Err(error) => failed = Some(error),
        }
    }
    assert!(stream.next().is_none(), "a stream that ended goes on");
    (pieces, failed, stream.stop().cloned(), stream.usage())
}

/// A stream of these events, in one chunk each, that ends as it should.
fn events(events: &[&str]) -> String {
    let mut script = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\n\r\n".to_string();
    for event in events {
        let event = format!("data: {event}\n\n");
        script += &format!("{:x}\r\n{event}\r\n", event.len());
    }
    script + "0\r\n\r\n"
}

fn sized(status: &str, fields: &str, body: &str) -> String {
    format!("HTTP/1.1 {status}\r\n{fields}Content-Length: {}\r\n\r\n{body}", body.len())
}

#[test]
fn a_recorded_answer_is_read_whole_and_streamed() {
    let usage = Some(Usage { prompt_tokens: 26, completion_tokens: 26 });
    let answer = whole(WHOLE).unwrap();
    assert_eq!((answer.text.as_str(), answer.stop, answer.usage), (CAFE, Stop::End, usage));
    for step in [usize::MAX, 7, 1] {
        let (pieces, failed, stop, counted) = streamed(STREAM, step);
        assert_eq!((pieces.concat().as_str(), failed, stop, counted), (CAFE, None, Some(Stop::End), usage), "by {step}");
        assert!(pieces.len() > 10, "by {step}: {pieces:?}");
    }
}

#[test]
fn an_answer_that_reached_its_token_limit_says_so() {
    // Its few tokens went into reasoning, which is not text of the answer.
    let answer = whole(WHOLE_LENGTH).unwrap();
    assert_eq!((answer.text.as_str(), answer.stop), ("", Stop::Length));
    assert_eq!(streamed(STREAM_LENGTH, usize::MAX), (vec![], None, Some(Stop::Length), None));
}

#[test]
fn an_answer_that_is_cut_off_is_an_error_wherever_the_cut_is() {
    let head = WHOLE.find("\r\n\r\n").unwrap() + 4;
    for end in [head, head + 100, WHOLE.len() - 1] {
        assert_eq!(whole(&WHOLE[..end]), Err(Error::Cut), "at {end}");
    }
    let head = STREAM.find("\r\n\r\n").unwrap() + 4;
    let reason = STREAM.find("\"finish_reason\":\"stop\"").unwrap();
    let mut last = 0;
    for end in (head..reason).step_by(97).filter(|&end| STREAM.is_char_boundary(end)) {
        let (pieces, failed, stop, _) = streamed(&STREAM[..end], usize::MAX);
        assert_eq!((failed, stop), (Some(Error::Cut), None), "at {end}");
        // What came before the cut was given, in order.
        assert!(CAFE.starts_with(&pieces.concat()) && pieces.len() >= last, "at {end}: {pieces:?}");
        last = pieces.len();
    }
    assert!(last > 10);
}

#[test]
fn a_stream_that_ends_in_order_but_without_a_reason_is_cut_off() {
    let text = r#"{"choices":[{"index":0,"delta":{"content":"half"},"finish_reason":null}]}"#;
    let last = r#"{"choices":[{"index":0,"delta":{},"finish_reason":"stop"}]}"#;
    let half = || vec!["half".to_string()];
    assert_eq!(streamed(&events(&[text]), usize::MAX), (half(), Some(Error::Cut), None, None));
    assert_eq!(streamed(&events(&[text, "[DONE]"]), usize::MAX), (half(), Some(Error::Cut), None, None));
    // The reason is what counts: some services never send `[DONE]`.
    assert_eq!(streamed(&events(&[text, last]), usize::MAX), (half(), None, Some(Stop::End), None));
    let no_reason = sized("200 OK", "", r#"{"choices":[{"message":{"content":"half"},"finish_reason":null}]}"#);
    assert!(matches!(whole(&no_reason), Err(Error::Malformed(_))));
}

#[test]
fn a_service_that_says_slow_down_is_busy_and_apart_from_other_refusals() {
    let body = r#"{"error":{"message":"Rate limit reached","type":"requests","code":"rate_limit_exceeded"}}"#;
    let busy = |status, retry_after, message: &str| Error::Busy { status, retry_after, message: message.to_string() };
    let cases = [
        (sized("429 Too Many Requests", "Retry-After: 7\r\n", body), busy(429, Some(Duration::from_secs(7)), "Rate limit reached")),
        (sized("429 Too Many Requests", "", body), busy(429, None, "Rate limit reached")),
        (sized("503 Service Unavailable", "Retry-After: Wed, 23 Dec 2026 07:28:00 GMT\r\n", "<html>"), busy(503, None, "")),
        (NO_SUCH_MODEL.to_string(), Error::Refused { status: 404, message: "The model `no-such-model` does not exist.".to_string() }),
        (sized("401 Unauthorized", "", r#"{"error":"Unauthorized"}"#), Error::Refused { status: 401, message: "Unauthorized".to_string() }),
        (sized("500 Internal Server Error", "", ""), Error::Refused { status: 500, message: String::new() }),
    ];
    for (script, want) in cases {
        assert_eq!(whole(&script), Err(want.clone()));
        assert_eq!(client(sends(&script, usize::MAX).0).stream(&question()).err(), Some(want));
    }
}

#[test]
fn an_error_in_the_middle_of_a_stream_comes_after_the_text_before_it() {
    let text = r#"{"choices":[{"index":0,"delta":{"content":"so far"},"finish_reason":null}]}"#;
    let error = r#"{"error":{"message":"out of memory","code":500}}"#;
    let want = (vec!["so far".to_string()], Some(Error::Failed("out of memory".to_string())), None, None);
    assert_eq!(streamed(&events(&[text, error, text]), usize::MAX), want);
}

#[test]
fn only_the_first_choice_is_read() {
    let choice = |index: u8, text: &str, stop: &str| format!(r#"{{"choices":[{{"index":{index},"delta":{{"content":"{text}"}},"finish_reason":{stop}}}]}}"#);
    let mixed = [choice(1, "no", "null"), choice(0, "yes", "null"), choice(1, "", "\"length\""), choice(0, "", "\"stop\""), choice(1, "no", "null")];
    let script = events(&mixed.iter().map(String::as_str).collect::<Vec<_>>());
    assert_eq!(streamed(&script, usize::MAX), (vec!["yes".to_string()], None, Some(Stop::End), None));
}

#[test]
fn what_is_not_an_answer_is_malformed() {
    for body in ["", "hello", "[]", "{}", r#"{"choices":[]}"#, r#"{"choices":[{"finish_reason":"stop"}]}"#, r#"{"choices":[{"message":{"content":5},"finish_reason":"stop"}]}"#] {
        assert!(matches!(whole(&sized("200 OK", "", body)), Err(Error::Malformed(_))), "{body}");
    }
    assert!(matches!(streamed(&events(&["hello"]), usize::MAX), (_, Some(Error::Malformed(_)), None, None)));
    // A service that does not stream answers whole, which is no stream.
    let (address, _peer) = sends(WHOLE, usize::MAX);
    assert!(matches!(client(address).stream(&question()), Err(Error::Malformed(_))));
}

#[test]
fn a_size_limit_holds_whole_and_streamed() {
    let small = |script: &str| client(sends(script, usize::MAX).0).with_options(Options { max_body: 700, ..Options::default() });
    assert_eq!(small(WHOLE).chat(&question()), Err(Error::TooLarge("the body")));
    let (pieces, failed, _, _) = collect(small(STREAM).stream(&question()).unwrap());
    assert_eq!(failed, Some(Error::TooLarge("the stream")));
    assert!(CAFE.starts_with(&pieces.concat()));
}

/// Sends `piece` every 20 ms until the client hangs up, for 20 s at most.
fn trickle(stream: &mut TcpStream, piece: &str) {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(20) {
        if stream.write_all(piece.as_bytes()).is_err() {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn a_time_limit_holds_for_a_silent_service_and_for_one_that_trickles() {
    let short = Options { timeout: Duration::from_millis(300), ..Options::default() };
    let start = Instant::now();
    // Silent after the head: the wait for the next piece is over.
    let (hang_up, told) = std::sync::mpsc::channel::<()>();
    let (address, silent) = peer(move |stream| {
        stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\n").unwrap();
        let _ = told.recv_timeout(Duration::from_secs(20));
    });
    let stream = client(address).with_options(short.clone()).stream(&question()).unwrap();
    assert_eq!(collect(stream), (vec![], Some(Error::Timeout), None, None));
    drop(hang_up);
    silent.join().unwrap();
    // Comments keep a stream alive for ever: the time for all of it is over.
    let (address, trickling) = peer(|stream| {
        stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\n").unwrap();
        trickle(stream, ": still here\n\n");
    });
    let stream = client(address).with_longest_stream(Duration::from_millis(300)).stream(&question()).unwrap();
    assert_eq!(collect(stream), (vec![], Some(Error::Timeout), None, None));
    trickling.join().unwrap();
    // A whole answer has one limit for all of it.
    let (address, trickling) = peer(|stream| {
        stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 100000\r\n\r\n").unwrap();
        trickle(stream, " ");
    });
    assert_eq!(client(address).with_options(short.clone()).chat(&question()), Err(Error::Timeout));
    trickling.join().unwrap();
    // So has a refusal, whose status is told all the same.
    let (address, trickling) = peer(|stream| {
        stream.write_all(b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 100000\r\n\r\n").unwrap();
        trickle(stream, " ");
    });
    let refused = client(address).with_options(short).stream(&question());
    assert!(matches!(refused, Err(Error::Busy { status: 503, .. })));
    trickling.join().unwrap();
    // (far more than the limits, for a busy machine, and far less than the peers go on)
    assert!(start.elapsed() < Duration::from_secs(8), "{:?}", start.elapsed());
}

#[test]
fn the_request_says_what_the_caller_said() {
    let mut chat = question();
    chat.max_tokens = Some(50);
    chat.temperature = Some(0.5);
    chat.extra.push(("stream_options".to_string(), json::decode(r#"{"include_usage":true}"#).unwrap()));
    let (address, thread) = sends(STREAM, usize::MAX);
    // (a slash at the end of the base makes no difference)
    let client = Client::new(&format!("http://{address}/v1/")).unwrap().with_key("not-a-secret");
    collect(client.stream(&chat).unwrap());
    let request = thread.join().unwrap();
    let (head, body) = request.split_once("\r\n\r\n").unwrap();
    assert!(head.starts_with("POST /v1/chat/completions HTTP/1.1\r\n"), "{head}");
    for field in ["Content-Type: application/json", "Accept: text/event-stream", "Authorization: Bearer not-a-secret"] {
        assert!(head.contains(&format!("\r\n{field}\r\n")), "{field}: {head}");
    }
    let want = r#"{"model":"granite","messages":[{"role":"system","content":"Answer in one short sentence."},{"role":"user","content":"What is a \"café\"?"}],"stream":true,"max_tokens":50,"temperature":0.5,"stream_options":{"include_usage":true}}"#;
    assert_eq!(body, want);
}

#[test]
fn a_request_that_cannot_be_right_is_refused() {
    let mut chat = question();
    chat.temperature = Some(f64::NAN);
    assert!(matches!(chat.to_json(false), Err(Error::BadRequest(_))));
    for names in [&["stream"][..], &["max_tokens"], &["seed", "seed"]] {
        let mut chat = question();
        chat.extra = names.iter().map(|name| (name.to_string(), Value::Number(1.0))).collect();
        assert!(matches!(chat.to_json(false), Err(Error::BadRequest(_))), "{names:?}");
    }
    for base in ["", "api.example.com/v1", "ftp://api.example.com", "https://api.example.com/v1?a=b", "https://api.example.com/v1#a"] {
        assert!(matches!(Client::new(base), Err(Error::BadRequest(_))), "{base}");
    }
}

#[test]
fn a_key_goes_in_clear_text_only_to_this_machine_or_when_allowed() {
    let sent = |base: &str, allow: bool| {
        let client = Client::new(base).unwrap().with_key("not-a-secret");
        let client = if allow { client.allow_cleartext_key() } else { client };
        client.request(&question(), false).is_ok()
    };
    for base in ["https://api.example.com/v1", "http://localhost:8000/v1", "http://127.0.0.1:8000/v1", "http://[::1]:8000/v1"] {
        assert!(sent(base, false), "{base}");
    }
    for base in ["http://api.example.com/v1", "http://10.0.0.5:8000/v1", "http://localhost.example.com/v1", "http://127.example.com/v1"] {
        assert!(!sent(base, false), "{base}");
        assert!(sent(base, true), "{base}");
    }
    assert!(Client::new("http://10.0.0.5:8000/v1").unwrap().request(&question(), false).is_ok(), "no key, nothing to protect");
    let empty = Client::new("https://api.example.com/v1").unwrap().with_key("").request(&question(), false);
    assert_eq!(empty.err(), Some(Error::BadRequest("the key is empty")));
    for key in ["", "a\r\nX-Admin: 1"] {
        let client = Client::new("https://api.example.com/v1").unwrap().with_key(key);
        assert!(matches!(client.chat(&question()), Err(Error::BadRequest(_))), "{key:?}");
    }
}

#[test]
fn a_key_is_never_printed() {
    let client = Client::new("https://api.example.com/v1").unwrap().with_key("not-a-secret");
    let printed = format!("{client:?} {client:#?}");
    assert!(printed.contains("[redacted]") && !printed.contains("not-a-secret"), "{printed}");
}

#[test]
fn every_role_reason_and_kind_of_text_has_its_own_word() {
    let messages = [Role::System, Role::User, Role::Assistant].map(|role| Message::new(role, "x")).to_vec();
    let body = Chat::new("m", messages).to_json(false).unwrap();
    let said = |role: &str| format!(r#"{{"role":"{role}","content":"x"}}"#);
    assert_eq!(body, format!(r#"{{"model":"m","messages":[{},{},{}],"stream":false}}"#, said("system"), said("user"), said("assistant")));
    let answer = |message: &str, reason: &str| {
        crate::Answer::read(format!(r#"{{"choices":[{{"message":{message},"finish_reason":"{reason}"}}]}}"#).as_bytes())
    };
    let words = [("stop", Stop::End), ("length", Stop::Length), ("content_filter", Stop::Filter), ("tool_calls", Stop::Other("tool_calls".into()))];
    for (word, stop) in words {
        assert_eq!(answer(r#"{"content":"a"}"#, word), Ok(crate::Answer { text: "a".into(), stop, usage: None }));
    }
    // No text is an empty answer; text of another kind is not one.
    for message in ["{}", r#"{"content":null}"#] {
        assert_eq!(answer(message, "stop").map(|answer| answer.text), Ok(String::new()), "{message}");
    }
    assert_eq!(answer(r#"{"content":["a"]}"#, "stop"), Err(Error::Malformed("the content is not text")));
}

#[test]
fn a_count_that_is_missing_or_below_nothing_is_no_count() {
    let counted = |usage: &str| {
        let body = format!(r#"{{"choices":[{{"message":{{}},"finish_reason":"stop"}}],"usage":{usage}}}"#);
        crate::Answer::read(body.as_bytes()).unwrap().usage
    };
    assert_eq!(counted(r#"{"prompt_tokens":3,"completion_tokens":0}"#), Some(Usage { prompt_tokens: 3, completion_tokens: 0 }));
    for usage in ["null", "{}", r#"{"prompt_tokens":3}"#, r#"{"completion_tokens":3}"#, r#"{"prompt_tokens":-1,"completion_tokens":3}"#] {
        assert_eq!(counted(usage), None, "{usage}");
    }
}

#[test]
fn a_count_and_a_reason_stay_when_later_events_have_none() {
    let used = r#"{"choices":[],"usage":{"prompt_tokens":3,"completion_tokens":4}}"#;
    let last = r#"{"error":null,"choices":[{"delta":{"content":"a"},"finish_reason":"stop"}],"usage":null}"#;
    let want = (vec!["a".to_string()], None, Some(Stop::End), Some(Usage { prompt_tokens: 3, completion_tokens: 4 }));
    assert_eq!(streamed(&events(&[used, last]), usize::MAX), want);
    let more = r#"{"choices":[{"delta":{"content":""},"finish_reason":null}]}"#;
    assert_eq!(streamed(&events(&[used, last, more, "[DONE]"]), usize::MAX), want);
    // Nothing is read after the end.
    assert_eq!(streamed(&events(&[used, last, "[DONE]", "hello"]), usize::MAX), want);
}

#[test]
fn a_reason_is_found_in_each_of_its_places() {
    let refused = |body: &str| match whole(&sized("400 Bad Request", "", body)) {
        Err(Error::Refused { status: 400, message }) => message,
        other => panic!("{other:?}"),
    };
    for body in [r#"{"error":{"message":"why"}}"#, r#"{"error":"why"}"#, r#"{"message":"why"}"#, r#""why""#] {
        assert_eq!(refused(body), "why", "{body}");
    }
    for body in ["why", "{}", r#"{"error":{}}"#, r#"{"error":{"message":5}}"#] {
        assert_eq!(refused(body), "", "{body}");
    }
}

#[test]
fn a_status_beside_the_successes_is_a_refusal() {
    let body = r#"{"choices":[{"message":{"content":"a"},"finish_reason":"stop"}]}"#;
    assert_eq!(whole(&sized("201 Created", "", body)).map(|answer| answer.text), Ok("a".into()));
    let refused = Error::Refused { status: 300, message: String::new() };
    let script = sized("300 Multiple Choices", "Content-Type: text/event-stream\r\n", body);
    assert_eq!(whole(&script), Err(refused.clone()));
    assert_eq!(client(sends(&script, usize::MAX).0).stream(&question()).err(), Some(refused));
}

#[test]
fn a_stream_is_known_by_its_content_type_however_it_is_written() {
    let last = r#"{"choices":[{"delta":{"content":"a"},"finish_reason":"stop"}]}"#;
    let opened = |kind: &str| {
        let script = events(&[last]).replace("Content-Type: text/event-stream\r\n", kind);
        client(sends(&script, usize::MAX).0).stream(&question()).map(|stream| collect(stream).0)
    };
    for kind in ["text/event-stream", "Text/Event-Stream", "text/event-stream ; charset=utf-8", "text/event-stream;charset=utf-8"] {
        assert_eq!(opened(&format!("Content-Type: {kind}\r\n")), Ok(vec!["a".to_string()]), "{kind}");
    }
    for field in ["", "Content-Type: application/json\r\n", "Content-Type: text/event-streams\r\n"] {
        assert_eq!(opened(field), Err(Error::Malformed("not a stream of events")), "{field}");
    }
}

#[test]
fn an_error_tells_a_person_what_happened() {
    let busy = |retry_after| Error::Busy { status: 429, retry_after, message: "wait".into() };
    let cases = [
        (Error::BadRequest("why"), "bad request: why"),
        (busy(Some(Duration::from_secs(7))), "the service is busy (429), try again in 7 s: wait"),
        (busy(None), "the service is busy (429): wait"),
        (Error::Refused { status: 404, message: "none".into() }, "the service refused (404): none"),
        (Error::Failed("out of memory".into()), "the service failed in the middle of its answer: out of memory"),
        (Error::Cut, "the answer was cut off"),
        (Error::Timeout, "timed out"),
        (Error::TooLarge("the body"), "too large: the body"),
        (Error::Malformed("not JSON"), "cannot read the answer: not JSON"),
    ];
    for (error, said) in cases {
        assert_eq!(error.to_string(), said);
    }
}

#[test]
fn a_failure_of_the_connection_keeps_its_kind() {
    use client::Error as Below;
    assert_eq!(Error::from(Below::BadUrl("why")), Error::BadRequest("why"));
    assert_eq!(Error::from(Below::BadRequest("why")), Error::BadRequest("why"));
    assert_eq!(Error::from(Below::Timeout), Error::Timeout);
    assert_eq!(Error::from(Below::TooLarge("why")), Error::TooLarge("why"));
    assert_eq!(Error::from(Below::Malformed("why")), Error::Malformed("why"));
    let refused = Below::Io(std::io::ErrorKind::ConnectionRefused);
    assert_eq!(Error::from(refused.clone()), Error::Connection(refused));
}

#[test]
fn a_whole_answer_is_asked_for_as_json_and_without_a_key_none_is_sent() {
    let (address, thread) = sends(WHOLE, usize::MAX);
    client(address).chat(&question()).unwrap();
    let request = thread.join().unwrap();
    assert!(request.contains("\r\nAccept: application/json\r\n") && !request.contains("Authorization"), "{request}");
    assert!(request.ends_with(r#""stream":false}"#), "{request}");
}
