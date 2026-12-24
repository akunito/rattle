//! What each call of the modules over `script` queues for the page, and on
//! which channel.

use crate::script::{ScriptError, in_page_event, take};
use crate::{frames, geo, js, notify, print, share, vibrate, workers};
use json::{Value, quote};
use std::fmt::Debug;

/// The one entry that `call` queues while the page handles an event.
fn queued<E: Debug>(call: impl FnOnce() -> Result<(), E>) -> String {
    in_page_event(call).unwrap();
    let mut entries = take();
    let entry = entries.pop().unwrap();
    assert!(entries.is_empty(), "{entries:?} too");
    entry
}

fn a_run(channel: &str, code: &str) -> String {
    let mut entry = format!("[\"run\",\"{channel}\",");
    quote(code, &mut entry);
    entry + "]"
}

#[test]
fn each_call_queues_its_own_snippet_on_its_channel() {
    let precise = geo::Options { high_accuracy: true, ..geo::Options::default() };
    assert_eq!(queued(|| geo::locate("place", &precise)), a_run("place", &geo::locate_snippet(&precise)));
    assert_eq!(queued(|| geo::watch("place", &precise)), a_run("place", &geo::watch_snippet(&precise)));
    let saved = notify::Notification { title: "Saved", ..notify::Notification::default() };
    assert_eq!(queued(|| notify::request("note")), a_run("note", notify::REQUEST));
    assert_eq!(queued(|| notify::show("note", &saved)), a_run("note", &notify::show_snippet(&saved)));
    assert_eq!(queued(|| print::page("paper")), a_run("paper", &print::snippet(None)));
    assert_eq!(queued(|| print::part("paper", "bill")), a_run("paper", &print::snippet(Some("bill"))));
    let link = share::Shared { url: Some("/news"), ..share::Shared::default() };
    assert_eq!(queued(|| share::share("sheet", &link)), a_run("sheet", &share::snippet(&link)));
    assert_eq!(queued(|| vibrate::pattern("buzz", &[5, 6])), a_run("buzz", &vibrate::snippet(&[5, 6])));
    assert_eq!(queued(|| vibrate::stop("buzz")), a_run("buzz", &vibrate::snippet(&[])));
    let args = [Value::Bool(true)];
    assert_eq!(queued(|| js::call("sum", "page.f", &args)), a_run("sum", &js::call_snippet("page.f", &args).unwrap()));
    assert_eq!(queued(|| js::ticks("tick", 10, 3)), a_run("tick", &js::ticks_snippet(10, 3)));
    assert_eq!(queued(|| js::fetch("load", "/x", "PUT", Some("b"))), a_run("load", &js::fetch_snippet("/x", "PUT", Some("b"))));
    assert_eq!(queued(|| workers::cancel("work")), a_run("work", "return null;"));
    let entry = queued(|| frames::start("move"));
    assert!(entry.starts_with(r#"["run","move",""#) && entry.contains("requestAnimationFrame"), "{entry}");
}

#[test]
fn an_end_is_a_message_to_the_snippet_that_runs() {
    assert_eq!(queued(|| geo::stop("place")), r#"["post","place",null]"#);
    assert_eq!(queued(|| notify::close("note")), r#"["post","note",null]"#);
    assert_eq!(queued(|| frames::stop("move")), r#"["post","move",null]"#);
}

#[test]
fn work_is_named_by_its_own_function() {
    fn one(input: &str) -> String {
        format!("one {input}")
    }
    fn two(input: &str) -> String {
        format!("{input} two")
    }
    let index = |work: workers::Work| {
        let entry = queued(|| workers::start("work", work, "in \"put\""));
        let rest = entry.strip_prefix(r#"["run","work","return await channel.work("#).expect(&entry);
        let (index, rest) = rest.split_once(',').unwrap();
        assert_eq!(rest, r#" \"in \\\"put\\\"\");"]"#);
        index.parse::<usize>().unwrap()
    };
    assert_ne!(index(one), 0);
    assert_ne!(index(one), index(two));
    assert_eq!(index(two), index(two));
}

#[test]
fn a_refused_call_queues_nothing() {
    let refused = in_page_event(|| [print::page("Paper"), geo::stop("click"), vibrate::stop("")]);
    for (result, channel) in refused.into_iter().zip(["Paper", "click", ""]) {
        assert_eq!(result, Err(ScriptError::BadChannel(channel.into())));
    }
    assert!(take().is_empty());
}
