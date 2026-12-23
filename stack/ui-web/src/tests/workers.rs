use crate::script::{self, ScriptError, in_page_event};
use crate::workers::{Call, Failure, Outcome, arrived, call, cancel, serve, snippet, start, ui_work_bytes};
use crate::{Aside, CUSTOM, contents, exchange, fill, ui_event, ui_stop};
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::task::{Context, Poll, Wake, Waker};
use ui::element::{Element, Node};
use ui_state::action::{Action, Policy, State};
use ui_state::events::{Control, Event};
use ui_state::runtime::{App, Outbox};

fn shout(input: &str) -> String {
    input.to_uppercase()
}

#[test]
fn each_end_of_the_work_is_told_apart() {
    assert_eq!(Outcome::read(r#"{"result":"42"}"#), Some(Outcome::Done("42".into())));
    assert_eq!(Outcome::read(r#"{"result":null}"#), Some(Outcome::Cancelled));
    assert_eq!(Outcome::read(r#"{"error":"unreachable"}"#), Some(Outcome::Failed("unreachable".into())));
    for other in ["", "null", r#"{"result":42}"#, r#"{"message":"42"}"#, r#"{"message":null}"#] {
        assert_eq!(Outcome::read(other), None, "{other:?}");
    }
}

#[test]
fn no_input_can_add_code_to_the_snippet() {
    assert_eq!(snippet(7, "a\"); alert(\"\n"), r#"return await channel.work(7, "a\"); alert(\"\n");"#);
}

#[test]
fn work_starts_only_where_a_browser_runs_the_app() {
    assert_eq!(start("sum", shout, "x"), Err(ScriptError::NoPage));
    assert_eq!(cancel("sum"), Err(ScriptError::NoPage));
    assert_eq!(start("click", shout, "x"), Err(ScriptError::BadChannel("click".into())));
}

#[test]
fn the_function_gets_the_text_in_the_buffer_and_leaves_its_own() {
    let write = |text: &str| {
        let at = ui_work_bytes(text.len());
        // SAFETY: the buffer has room for this many bytes until the next call.
        unsafe { std::ptr::copy_nonoverlapping(text.as_ptr(), at, text.len()) };
    };
    // ß has the longer capital SS, and a shorter text follows a longer one.
    for (input, output) in [("straße ü", "STRASSE Ü"), ("a", "A"), ("", "")] {
        write(input);
        let len = serve(shout);
        let at = ui_work_bytes(len);
        // SAFETY: as above.
        let text = unsafe { std::slice::from_raw_parts(at, len) };
        assert_eq!(std::str::from_utf8(text), Ok(output));
    }
}

#[derive(Default)]
struct Woken(AtomicUsize);

impl Wake for Woken {
    fn wake(self: Arc<Self>) {
        self.0.fetch_add(1, Ordering::Relaxed);
    }
}

fn poll(call: &mut Call) -> Poll<Result<String, Failure>> {
    Pin::new(call).poll(&mut Context::from_waker(Waker::noop()))
}

/// The snippets that go to the page after the events so far, shortened to
/// whether each starts work or stops it.
fn sent() -> Vec<&'static str> {
    script::take().iter().map(|entry| if entry.contains(": null;") { "stop" } else { "work" }).collect()
}

#[test]
fn a_call_is_ready_once_its_own_outcome_arrives() {
    for (detail, result) in [
        (r#"{"result":"42"}"#, Ok("42".to_owned())),
        (r#"{"result":null}"#, Err(Failure::Cancelled)),
        (r#"{"error":"unreachable"}"#, Err(Failure::Failed("unreachable".into()))),
    ] {
        let woken = Arc::new(Woken::default());
        let mut sum = in_page_event(|| call("sum", shout, "x"));
        assert_eq!(sent(), ["work"]);
        let waker = Waker::from(Arc::clone(&woken));
        assert!(Pin::new(&mut sum).poll(&mut Context::from_waker(&waker)).is_pending());
        arrived("other", detail);
        arrived("sum", r#"{"message":"42"}"#);
        assert!(poll(&mut sum).is_pending(), "{detail}");
        assert!(Pin::new(&mut sum).poll(&mut Context::from_waker(&waker)).is_pending());
        arrived("sum", detail);
        assert_eq!(woken.0.load(Ordering::Relaxed), 1);
        assert_eq!(poll(&mut sum), Poll::Ready(result));
        in_page_event(|| drop(sum));
        assert!(sent().is_empty(), "work that has ended needs no stop");
    }
}

#[test]
fn a_call_that_never_started_says_why() {
    assert_eq!(poll(&mut call("sum", shout, "x")), Poll::Ready(Err(Failure::NotStarted(ScriptError::NoPage))));
    let mut click = in_page_event(|| call("click", shout, "x"));
    assert_eq!(poll(&mut click), Poll::Ready(Err(Failure::NotStarted(ScriptError::BadChannel("click".into())))));
}

#[test]
fn other_work_on_the_channel_ends_a_call() {
    in_page_event(|| {
        let mut first = call("sum", shout, "1");
        let mut second = call("sum", shout, "2");
        assert_eq!(poll(&mut first), Poll::Ready(Err(Failure::Cancelled)));
        drop(first);
        assert_eq!(sent(), ["work", "work"], "the end of the first leaves the second alone");
        assert!(poll(&mut second).is_pending());
        start("sum", shout, "3").unwrap();
        assert_eq!(poll(&mut second), Poll::Ready(Err(Failure::Cancelled)));
        drop(second);
        assert_eq!(sent(), ["work"]);
    });
}

#[test]
fn dropping_a_call_stops_its_work() {
    in_page_event(|| {
        drop(call("sum", shout, "1"));
        assert_eq!(sent(), ["work", "stop"]);
    });
    arrived("sum", r#"{"result":null}"#);
}

/// Shows how its one call stands.
struct Sum;

impl App for Sum {
    type State = Action<String, String, Failure>;
    type Msg = ();

    fn update(_: &mut Self::State, _: (), _: &mut Outbox<()>) {}

    fn on_event(sum: &mut Self::State, name: &str, _: Event<'_>, _: &mut Control, _: &mut Outbox<()>) {
        if name == "go" {
            sum.start("x".to_owned());
        }
        sum.poll(&mut Context::from_waker(Waker::noop()));
    }

    fn view(sum: &Self::State) -> Element {
        let text = match sum.state() {
            State::Done(text) => text.clone(),
            other => format!("{other:?}"),
        };
        let root = Node::new("p").unwrap().attr("data-on-click", "go").unwrap().attr("data-on-sum", "sum").unwrap();
        Element::node(root.child(Element::text(&text)).unwrap())
    }

    fn message(_: &str) -> Option<()> {
        None
    }
}

#[test]
fn each_app_has_the_answer_in_the_handler_of_its_event() {
    let open = || crate::start::<Sum>(Action::new(Policy::CancelPrevious, |text: String| call("sum", shout, &text)));
    let press = || {
        assert!(fill(&[0_u32, 0, 6, 7].map(u32::to_le_bytes).concat()));
        ui_event();
        String::from_utf8(contents()).unwrap()
    };
    let answer = |text: &str| {
        let words = [CUSTOM, 0, 3].map(u32::to_le_bytes).concat();
        assert!(fill(&[&words[..], format!("sum{{\"result\":\"{text}\"}}").as_bytes()].concat()));
        ui_event();
        String::from_utf8(contents()).unwrap()
    };
    open();
    assert!(press().contains("Pending"));
    let first = exchange(Aside::default());
    open();
    assert!(press().contains("Pending"));
    // The same channel in two apps: each answer reaches its own.
    assert!(answer("second").contains(r#"[["text",[0],"second"]]"#));
    let second = exchange(first);
    assert!(answer("first").contains(r#"[["text",[0],"first"]]"#));
    ui_stop();
    drop(second);
}
