//! Work that blocks and that the system gives no time limit for, such as a name lookup or a connect, on threads of its
//! own.
//!
//! Owns: `Helpers`, which holds the most threads that run at once and the line of work that waits for one, and `Asked`,
//! which waits for an answer, as a future or with a deadline. Never absorbs: what the work is (`dial`, `net`).
//!
//! The properties, tested in `tests/helper.rs`: no more threads run than the limit, however many answers were given up;
//! an answer is waited for only until its deadline; work that nobody waits for any more leaves the line; work that
//! waited is done once a thread is free; work that panics is an error for the one who asked.

use std::collections::VecDeque;
use std::future::Future;
use std::io;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard};
use std::task::{Context, Poll, Wake, Waker};
use std::thread::{self, Thread};
use std::time::Instant;

type Work = Box<dyn FnOnce() + Send>;

/// Threads for one kind of work. A thread ends when nothing is in the line.
pub(crate) struct Helpers {
    limit: usize,
    state: Mutex<State>,
}

struct State {
    running: usize,
    next: u64,
    line: VecDeque<(u64, Work)>,
}

impl Helpers {
    pub(crate) const fn new(limit: usize) -> Helpers {
        Helpers { limit, state: Mutex::new(State { running: 0, next: 0, line: VecDeque::new() }) }
    }

    /// Has a thread do `work`: a new one, or, when as many run as may, the first that is free.
    pub(crate) fn ask<T: Send + 'static>(
        &'static self, work: impl FnOnce() -> io::Result<T> + Send + 'static,
    ) -> io::Result<Asked<T>> {
        let answer = Arc::new(Mutex::new(Answer { result: None, waker: None }));
        let theirs = Arc::clone(&answer);
        let work = move || {
            let panicked = |_| Err(io::Error::other("the work panicked"));
            let result = catch_unwind(AssertUnwindSafe(work)).unwrap_or_else(panicked);
            let waker = {
                let mut answer = theirs.lock().unwrap_or_else(|e| e.into_inner());
                answer.result = Some(result);
                answer.waker.take()
            };
            if let Some(waker) = waker {
                waker.wake();
            }
        };
        let mut state = self.state();
        let number = state.next;
        state.next += 1;
        state.line.push_back((number, Box::new(work)));
        let more = state.running < self.limit;
        if more {
            state.running += 1;
        }
        drop(state);
        let asked = Asked { helpers: self, number, answer };
        if more && let Err(error) = thread::Builder::new().name("runtime-helper".into()).spawn(|| self.serve()) {
            self.state().running -= 1;
            return Err(error);
        }
        Ok(asked)
    }

    /// One thread: does what is in the line until it is empty.
    fn serve(&self) {
        loop {
            let mut state = self.state();
            let Some((_, work)) = state.line.pop_front() else {
                state.running -= 1;
                return;
            };
            drop(state);
            work();
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// How many threads run and how much waits for one.
    #[cfg(test)]
    pub(crate) fn load(&self) -> (usize, usize) {
        let state = self.state();
        (state.running, state.line.len())
    }
}

struct Answer<T> {
    result: Option<io::Result<T>>,
    waker: Option<Waker>,
}

/// The answer to come. Dropped, it is given up: work that has not begun is not done, and what a thread is doing is left
/// to finish alone.
pub(crate) struct Asked<T> {
    helpers: &'static Helpers,
    number: u64,
    answer: Arc<Mutex<Answer<T>>>,
}

impl<T> Asked<T> {
    /// Holds this thread until the answer is there, or fails with `TimedOut` at `deadline`.
    pub(crate) fn wait(mut self, deadline: Instant) -> io::Result<T> {
        let waker = Waker::from(Arc::new(Unpark(thread::current())));
        let mut context = Context::from_waker(&waker);
        loop {
            if let Poll::Ready(result) = Pin::new(&mut self).poll(&mut context) {
                return result;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(io::ErrorKind::TimedOut.into());
            }
            thread::park_timeout(left);
        }
    }
}

impl<T> Future for Asked<T> {
    type Output = io::Result<T>;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<T>> {
        let mut answer = self.answer.lock().unwrap_or_else(|e| e.into_inner());
        match answer.result.take() {
            Some(result) => Poll::Ready(result),
            None => {
                answer.waker = Some(cx.waker().clone());
                Poll::Pending
            }
        }
    }
}

impl<T> Drop for Asked<T> {
    fn drop(&mut self) {
        // The work is dropped after the lock is given back.
        let _given_up = {
            let mut state = self.helpers.state();
            let place = state.line.iter().position(|(number, _)| *number == self.number);
            place.and_then(|place| state.line.remove(place))
        };
    }
}

struct Unpark(Thread);

impl Wake for Unpark {
    fn wake(self: Arc<Self>) {
        self.0.unpark();
    }
}
