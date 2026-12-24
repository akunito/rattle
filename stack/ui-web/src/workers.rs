//! Heavy work off the page's main thread: a pure function runs in a browser
//! worker, and typing, scrolling and animations go on meanwhile.
//!
//! Owns: `Work`, starting and cancelling it on a channel, reading its
//! `Outcome`, the future `Call` that waits for one, and the exports that a
//! worker calls. Never absorbs: making the worker, which is `work.js`, the
//! channel rules, which stay `script`'s, or an executor: the event on the
//! channel tells the app to poll.
//!
//! A worker gets its own instance of the app's Wasm, with its own memory. So
//! the function sees its input and nothing else: no signal, no DOM and no
//! `thread_local` or `static` that the page has set.
//!
//! The properties it keeps, tested in `tests/workers.rs`: a detail reads as an
//! outcome only if it is one that a worker sends, and no `Call` waits for work
//! that has ended or was replaced.

use crate::js::Answer;
use crate::script::{ScriptError, run};
use json::{Value, quote};
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::pin::Pin;
use std::rc::Rc;
use std::task::{Context, Poll, Waker};

/// A function that a worker can run. It takes and gives text, JSON for
/// instance, and has nothing captured, so the worker needs only its index.
pub type Work = fn(&str) -> String;

/// How the work on a channel ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// What the function returned.
    Done(String),
    /// `cancel` ended it.
    Cancelled,
    /// The function panicked, or the page can start no worker.
    Failed(String),
}

impl Outcome {
    /// Reads the detail of a custom event on the channel. `None` when it is
    /// not one that a worker sends.
    pub fn read(detail: &str) -> Option<Outcome> {
        match Answer::read(detail)? {
            Answer::Done(Value::String(output)) => Some(Outcome::Done(output)),
            Answer::Done(Value::Null) => Some(Outcome::Cancelled),
            Answer::Failed(why) => Some(Outcome::Failed(why)),
            Answer::Done(_) | Answer::Message(_) => None,
        }
    }
}

/// The snippet `start` sends for the function at `index`.
pub fn snippet(index: usize, input: &str) -> String {
    let mut code = format!("return await channel.work({index}, ");
    quote(input, &mut code);
    code.push_str(");");
    code
}

/// Runs `work` on `input` in a new worker once this event is handled. One
/// `Outcome` comes back on `channel`. Work that still runs on that channel
/// is stopped without an outcome, and so is all work when the app stops.
pub fn start(channel: &str, work: Work, input: &str) -> Result<(), ScriptError> {
    // Rattle casts no function pointer to an integer.
    // SAFETY: `Work` is a plain function pointer, which has the size of a `usize`; `ui_work` turns it back.
    let index = unsafe { std::mem::transmute::<Work, usize>(work) };
    run(channel, &snippet(index, input))?;
    // The page tells nobody of work that was replaced.
    if let Some(replaced) = take(channel) {
        settle(&replaced, Err(Failure::Cancelled));
    }
    Ok(())
}

/// Stops the work on `channel`, which answers `Cancelled`, unless the same
/// event puts something else there.
pub fn cancel(channel: &str) -> Result<(), ScriptError> {
    // An answer now would be taken for that of the new work.
    run(channel, "return channel.signal.aborted ? new Promise(() => {}) : null;")
}

/// Why a `Call` has no output.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Failure {
    /// `cancel` ended the work, or other work took its channel.
    Cancelled,
    /// The function panicked, or the page can start no worker.
    Failed(String),
    /// It was never sent to the page.
    NotStarted(ScriptError),
}

#[derive(Default)]
pub(crate) struct Slot {
    result: Option<Result<String, Failure>>,
    waker: Option<Waker>,
}

type Reply = Rc<RefCell<Slot>>;

/// The calls of one app that wait for their work, by channel.
pub(crate) type Calls = BTreeMap<String, Reply>;

thread_local! {
    static WAITING: RefCell<Calls> = const { RefCell::new(BTreeMap::new()) };
    // Set by the first call, so that an app without one does not carry the
    // code that reads an answer.
    static ARRIVED: Cell<Option<fn(&str, &str)>> = const { Cell::new(None) };
}

/// Puts the calls of the app that runs next in place of those that wait now.
pub(crate) fn exchange(next: Calls) -> Calls {
    WAITING.replace(next)
}

fn take(channel: &str) -> Option<Reply> {
    WAITING.with_borrow_mut(|waiting| waiting.remove(channel))
}

fn settle(reply: &Reply, result: Result<String, Failure>) {
    let mut slot = reply.borrow_mut();
    slot.result = Some(result);
    if let Some(waker) = slot.waker.take() {
        drop(slot);
        waker.wake();
    }
}

/// An event reached the app: the call that waits for it is done before any
/// handler runs.
pub(crate) fn arrived(channel: &str, detail: &str) {
    if let Some(read) = ARRIVED.get() {
        read(channel, detail);
    }
}

fn finish(channel: &str, detail: &str) {
    let Some(outcome) = Outcome::read(detail) else { return };
    if let Some(reply) = take(channel) {
        settle(&reply, match outcome {
            Outcome::Done(output) => Ok(output),
            Outcome::Cancelled => Err(Failure::Cancelled),
            Outcome::Failed(why) => Err(Failure::Failed(why)),
        });
    }
}

/// The future of work in a worker, made by `call`. Keep it with the
/// component, in a `ui_state::action::Action` for instance: dropping it stops
/// the work.
pub struct Call {
    channel: String,
    reply: Reply,
}

/// `start` as a future. It is ready when the event on `channel` arrives, so
/// poll it in the handler of that event. A channel has one call at a time: a
/// new one, or `start`, ends the earlier one with `Failure::Cancelled`.
pub fn call(channel: &str, work: Work, input: &str) -> Call {
    let call = Call { channel: channel.to_owned(), reply: Reply::default() };
    match start(channel, work, input) {
        Ok(()) => {
            ARRIVED.set(Some(finish));
            WAITING.with_borrow_mut(|waiting| waiting.insert(call.channel.clone(), Rc::clone(&call.reply)));
        }
        Err(error) => settle(&call.reply, Err(Failure::NotStarted(error))),
    }
    call
}

impl Future for Call {
    type Output = Result<String, Failure>;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let mut slot = self.reply.borrow_mut();
        match slot.result.take() {
            Some(result) => Poll::Ready(result),
            None => {
                slot.waker = Some(cx.waker().clone());
                Poll::Pending
            }
        }
    }
}

impl Drop for Call {
    fn drop(&mut self) {
        // Only the call that waits on the channel may stop what runs there.
        // Nothing waits once the thread, and its list with it, is ending.
        let waits = WAITING.try_with(|waiting| {
            let mut waiting = waiting.borrow_mut();
            let mine = waiting.get(&self.channel).is_some_and(|reply| Rc::ptr_eq(reply, &self.reply));
            if mine {
                waiting.remove(&self.channel);
            }
            mine
        });
        if waits == Ok(true) {
            // Outside an event the app is ending, and its work with it.
            let _ = cancel(&self.channel);
        }
    }
}

thread_local! {
    // The input, then the output, of the one function a worker runs.
    static TEXT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

/// Room for `len` bytes of input, or the output of that length.
#[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
pub extern "C" fn ui_work_bytes(len: usize) -> *mut u8 {
    TEXT.with_borrow_mut(|text| {
        text.resize(len, 0);
        text.as_mut_ptr()
    })
}

/// Runs `work` on the text in the buffer, leaves its output there and
/// returns the length.
pub fn serve(work: Work) -> usize {
    let input = String::from_utf8(TEXT.take()).expect("work.js writes UTF-8");
    let output = work(&input).into_bytes();
    let len = output.len();
    TEXT.set(output);
    len
}

/// `serve` for the function at `index` in the module's table.
#[cfg(target_arch = "wasm32")]
#[unsafe(no_mangle)]
pub extern "C" fn ui_work(index: usize) -> usize {
    assert!(index != 0, "no function has the index 0");
    // SAFETY: on wasm32 a function pointer is an index in the module's table,
    // and `start` made this one from a `Work` of the same module. A call
    // through any other index traps, as WebAssembly checks the signature.
    serve(unsafe { std::mem::transmute::<usize, Work>(index) })
}
