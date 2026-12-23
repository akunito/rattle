//! `supervisor`: keeps the port of a server open while its process dies and is replaced. See issue #1162.
//!
//! A program built with Rattle aborts on a panic: nothing unwinds, so nothing inside the process can contain it.
//! What can is another process. The supervisor binds the address, starts the server as a worker with the listening
//! socket as its standard input (`server::inherited` takes it from there), waits for it, and starts another when it
//! dies. It reads no request and holds none of the program's state, so a request has nothing in it to break.
//!
//! What it keeps, tested in `tests.rs`: the socket belongs to the supervisor, so while a worker is replaced a new
//! connection waits in the system's queue and the next worker answers it; one worker's death costs the other
//! workers and their connections nothing; a worker that ends with status 0 was meant to end and is not replaced;
//! one that keeps dying is started again at most every `MAX_WAIT`, for ever when it is killed (a request may be
//! doing it), but only `MAX_REFUSALS` times when it gives up by itself at the start (a bad argument or a missing
//! file, which no restart mends); the workers are killed when `run` returns.
//!
//! What it does not do: the request that made the worker abort gets no answer, and neither do the others that this
//! worker had in hand. Their connections end. README.md says what else stays open.
//!
//! The half that starts programs (`run`) is built with rustc on Unix only: Rattle's `std` cannot start a process.

#[cfg(all(unix, panic = "unwind"))]
mod run;
#[cfg(all(unix, panic = "unwind"))]
pub use run::run;

use std::ffi::OsString;
use std::time::Duration;

/// The most workers one supervisor starts.
pub const MAX_WORKERS: usize = 64;
/// The longest wait before a worker that keeps dying is started again.
pub const MAX_WAIT: Duration = Duration::from_secs(1);
/// The first wait; it doubles with each quick death after that. (The first death of a worker costs no wait.)
const FIRST_WAIT: Duration = Duration::from_millis(50);
/// A worker that lived this long was well: its next death is a first one again.
const STEADY: Duration = Duration::from_secs(5);
/// A worker that ends by itself, with a status other than 0, sooner than this did not start.
const START: Duration = Duration::from_secs(1);
/// How many times in a row a worker may fail to start before the supervisor gives up.
pub const MAX_REFUSALS: u32 = 5;

/// What to run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    pub program: OsString,
    pub args: Vec<OsString>,
    /// How many copies of the program run side by side, 1 to `MAX_WORKERS`. More than one only for a program that
    /// keeps no state of its own: they share the socket, and neither memory nor a database file.
    pub workers: usize,
}

/// Reads `[--workers N] ADDRESS PROGRAM [ARG]...`: the address to listen on, and what to run. Everything after
/// PROGRAM is the program's.
pub fn parse_args(args: &[OsString]) -> Result<(String, Settings), String> {
    let mut rest = args.iter();
    let mut next = rest.next();
    let mut workers = 1;
    if next.is_some_and(|arg| arg == "--workers") {
        let number = rest.next().and_then(|arg| arg.to_str()).and_then(|text| text.parse().ok());
        workers = number.filter(|n| (1..=MAX_WORKERS).contains(n)).ok_or_else(|| format!("--workers wants a number from 1 to {MAX_WORKERS}"))?;
        next = rest.next();
    }
    let address = next.and_then(|arg| arg.to_str()).filter(|arg| !arg.starts_with('-')).ok_or("the address to listen on is missing")?;
    let program = rest.next().ok_or("the program to run is missing")?;
    Ok((address.to_owned(), Settings { program: program.clone(), args: rest.cloned().collect(), workers }))
}

/// How a worker ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    /// By itself, with this status.
    Status(i32),
    /// By a signal, as an abort ends it; or it could not be started again for a shortage of the system.
    Killed,
}

/// What follows the end of a worker.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Next {
    /// It was meant to end.
    Finished,
    /// Another one is started after this wait.
    Again(Duration),
    /// It does not start, and never will.
    GiveUp,
}

/// The deaths of the workers in one place, one after the other.
#[derive(Default)]
pub struct History {
    /// Deaths in a row of workers that did not live for `STEADY`.
    quick: u32,
    /// Of the last ones, how many in a row did not start.
    refusals: u32,
}

impl History {
    /// Takes note of a worker that lived for `lived` and ended with `end`.
    pub fn ended(&mut self, end: End, lived: Duration) -> Next {
        if end == End::Status(0) {
            return Next::Finished;
        }
        // A worker that was killed says nothing about its start, however soon: a request can do that, and must
        // never make the supervisor give up.
        self.refusals = if matches!(end, End::Status(_)) && lived < START { self.refusals.saturating_add(1) } else { 0 };
        if self.refusals >= MAX_REFUSALS {
            return Next::GiveUp;
        }
        self.quick = if lived >= STEADY { 1 } else { self.quick.saturating_add(1) };
        Next::Again(match self.quick {
            1 => Duration::ZERO,
            deaths => FIRST_WAIT.saturating_mul(1 << (deaths - 2).min(16)).min(MAX_WAIT),
        })
    }
}

#[cfg(test)]
mod tests;
