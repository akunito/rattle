//! What the module exports to `worker.js`, and the state behind it.
//!
//! A Worker runs one request's code at a time, so the state is one thread's.

use crate::exchange::{head, refused, Answer, Head, Piece};
use http::router::Router;
use server::{Handler, MAX_BODY};
use std::cell::{OnceCell, RefCell};

struct App {
    router: Router<Handler>,
    /// Requests for a path that no route has go on to what is behind the Worker.
    in_front: bool,
}

struct State {
    /// What the host wrote last, or what is there for it to read.
    buffer: Vec<u8>,
    /// The answers whose body the host has not read to its end, by number.
    open: Vec<Option<Answer>>,
}

thread_local! {
    /// The apps of Durable Objects, by the name of their class.
    static OBJECTS: RefCell<Vec<(&'static str, Router<Handler>)>> = const { RefCell::new(Vec::new()) };
    static APP: OnceCell<App> = const { OnceCell::new() };
    static STATE: RefCell<State> = const { RefCell::new(State { buffer: Vec::new(), open: Vec::new() }) };
}

fn set(router: Router<Handler>, in_front: bool) {
    let fresh = APP.with(|app| app.set(App { router, in_front }).is_ok());
    assert!(fresh, "the app was started before");
}

/// Serves `router` as the whole site: a path that no route has is a 404. Call it once, from `worker_start`.
pub fn start(router: Router<Handler>) {
    set(router, false);
}

/// Serves `router` in front of a site and its cache: a request for a path that no route has goes on to them, with a
/// body of any length. A handler lets one go on with `pass`.
///
/// A route guards only the paths it matches. `/members/:page` says nothing about `/members` or `/members/a/b`, and
/// `/Members/a` goes on too, which is the same page on a site that ignores case. The same path with other percent
/// encoding, more slashes or an encoded `..` (`/%6dembers/a`, `//members/a`) does not go on: it is a 404. The site may
/// know still more spellings, so it should check what it must keep private itself.
pub fn start_in_front(router: Router<Handler>) {
    set(router, true);
}

/// Serves `router` in the Durable Objects of `class`. Call it from `worker_start`, beside `start` or `start_in_front`.
/// A handler of the Worker sends a request there with `object`, and a handler here reads and writes the object's own
/// database with `storage`.
pub fn start_object(class: &'static str, router: Router<Handler>) {
    OBJECTS.with_borrow_mut(|objects| {
        assert!(objects.iter().all(|(name, _)| *name != class), "the class was started before");
        objects.push((class, router));
    });
}

/// The answer to the request with the head `head`, by the app that it is for.
fn answer(head: Head, body: &[u8]) -> Answer {
    match head.object.clone() {
        None => APP.with(|app| head.answer(body, &app.get().expect("worker_start starts the app").router)),
        Some(class) => OBJECTS.with_borrow(|objects| {
            let (_, router) = objects.iter().find(|(name, _)| *name == class).expect("worker_start starts the class");
            head.answer(body, router)
        }),
    }
}

/// Makes the buffer `length` bytes long and says where it is. The address holds until the next call.
#[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
pub extern "C" fn worker_bytes(length: usize) -> *mut u8 {
    STATE.with_borrow_mut(|state| {
        state.buffer.clear();
        state.buffer.resize(length, 0);
        state.buffer.as_mut_ptr()
    })
}

/// Where the bytes are that the last call left for the host.
#[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
pub extern "C" fn worker_output() -> *const u8 {
    STATE.with_borrow(|state| state.buffer.as_ptr())
}

/// How many they are.
#[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
pub extern "C" fn worker_length() -> usize {
    STATE.with_borrow(|state| state.buffer.len())
}

/// The longest body that the app takes. The host need not read more than one byte past it.
#[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
pub extern "C" fn worker_body_limit() -> usize {
    MAX_BODY
}

fn take() -> Vec<u8> {
    STATE.with_borrow_mut(|state| std::mem::take(&mut state.buffer))
}

/// 1 when the request whose head is in the buffer goes on, whatever its body is.
#[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
pub extern "C" fn worker_passes() -> u32 {
    let text = take();
    APP.with(|app| {
        let app = app.get().expect("worker_start starts the app");
        u32::from(app.in_front && head(&text).is_some_and(|head| head.is_unknown_to(&app.router)))
    })
}

/// Answers the request in the buffer, whose first `length` bytes are its head. Leaves the answer's head in the buffer,
/// and gives the number to ask for its body with.
#[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
pub extern "C" fn worker_fetch(length: usize) -> usize {
    let text = take();
    let (first, body) = text.split_at(length.min(text.len()));
    // The state is not borrowed while the app runs.
    let answer = head(first).map_or_else(refused, |head| answer(head, body));
    STATE.with_borrow_mut(|state| {
        state.buffer = answer.head().into_bytes();
        let free = state.open.iter().position(Option::is_none).unwrap_or(state.open.len());
        if free == state.open.len() {
            state.open.push(None);
        }
        state.open[free] = Some(answer);
        free
    })
}

/// Goes on with answer `number`, whose head had an `ask`: the buffer has what the host found. Leaves the new head in the
/// buffer, which may ask again. 0 when that answer asked nothing.
#[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
pub extern "C" fn worker_resume(number: usize) -> u32 {
    let found = take();
    let Some(answer) = STATE.with_borrow_mut(|state| state.open.get_mut(number)?.take()) else { return 0 };
    let Some(answer) = answer.resume(&found) else { return 0 };
    STATE.with_borrow_mut(|state| {
        state.buffer = answer.head().into_bytes();
        state.open[number] = Some(answer);
    });
    1
}

/// The next piece of answer `number`: 1 when it is in the buffer, 0 at the end, 2 when the body is cut. After 0 and 2
/// the answer is forgotten.
#[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
pub extern "C" fn worker_next(number: usize) -> u32 {
    let Some(mut answer) = STATE.with_borrow_mut(|state| state.open.get_mut(number)?.take()) else { return 2 };
    match answer.next() {
        Piece::Bytes(bytes) => STATE.with_borrow_mut(|state| {
            state.buffer = bytes;
            state.open[number] = Some(answer);
            1
        }),
        Piece::End => 0,
        Piece::Cut => 2,
    }
}

/// Forgets answer `number`: the client left.
#[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
pub extern "C" fn worker_cancel(number: usize) {
    let left = STATE.with_borrow_mut(|state| state.open.get_mut(number)?.take());
    // Dropped here, where the app's own code may run and the state is free again.
    drop(left);
}
