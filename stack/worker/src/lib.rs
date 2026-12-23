//! `worker`: runs a stack app as a Cloudflare Worker. See issues #1419 and
//! #1420.
//!
//! Owns: the functions that a Wasm module exports to its JavaScript host
//! (`src/worker.js`), and the conversion between the host's request and
//! answer and the app's own `Router<Handler>`. The same router that
//! `server::serve` puts on a socket answers here unchanged: the request is
//! written as HTTP/1.1 and `server::respond` answers it in memory. So routing,
//! 404 and 405, the body limit and `HEAD` behave exactly as they do behind a
//! socket.
//!
//! How the two sides talk: one buffer in the module's memory, which both read
//! and write. The host asks for room with `worker_bytes`, writes the request
//! there (its head as JSON, then its body) and calls `worker_fetch`. The
//! buffer then has the head of the answer as JSON. `worker_next` puts the next
//! piece of the body there, so a streamed answer is made as the client reads
//! it. No code of this crate is `unsafe`.
//!
//! A database (`store.rs`) answers later, and a handler can't wait. So the head
//! of the answer may be a question for the host instead. The host does the work,
//! puts what it found in the buffer and calls `worker_resume`, which leaves the
//! next head there.
//!
//! The properties it keeps, tested in `tests.rs`: the answers are those of a
//! socket; a method, target or header that could end its line is refused, and
//! the app never sees it; the body's real length is the only one; each
//! `Set-Cookie` stays on its own; a streamed body that fails, or does not have
//! the length it promised, is cut, never complete; a first piece that fails is
//! a clean 500; what the app did not decide is passed on in front of a site.
//!
//! A panic ends a Wasm instance. `worker.js` answers it with the 500 of
//! `server` and starts a new instance for the next request, so what the app
//! kept in memory is gone. A handler should return an error (`server::fallible`).

pub mod abi;
mod exchange;
mod store;

pub use abi::{start, start_in_front, start_object};
pub use store::{d1, object, storage, Failed, Row, Rows, Statement, Value};

use http::response::Response;

/// Marks the answer of `pass`. The host never sends it on.
const PASS: &str = "X-Worker-Pass";
/// Marks an answer that stands for the one that comes after the host's work. The host never sends it on.
const ASK: &str = "X-Worker-Ask";

/// The answer of a handler that lets the request go on, unchanged, to what is behind the Worker: the cache, then the
/// site. Headers added to it (`Response::header`) are set on the answer that comes back.
///
/// ```ignore
/// Router::<Handler>::new().route("GET", "/members/:page", Box::new(|call| match call.request.header("Cookie") {
///     Some(_) => worker::pass(),
///     None => Response::text(401, "sign in first"),
/// }))
/// ```
pub fn pass() -> Response {
    Response::new(204).header(PASS, "1").expect("a valid header")
}

#[cfg(test)]
mod tests;
