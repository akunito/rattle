//! The half that starts programs. One thread looks after every worker: it asks each whether it has ended, sleeps for
//! `TICK` and asks again.

use crate::{End, History, Next, Settings, MAX_WORKERS};
use std::io::{self, Write};
use std::net::TcpListener;
use std::os::fd::OwnedFd;
use std::os::unix::process::ExitStatusExt;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// How soon the end of a worker, or a stop, is seen.
const TICK: Duration = Duration::from_millis(10);

/// One of the `workers`: the process that has it now, or when the next one starts.
struct Place {
    number: usize,
    state: State,
    history: History,
}

enum State {
    Running(Child, Instant),
    /// Dead, until then.
    Waiting(Instant),
    Finished,
}

/// Kills and reaps its worker, however `run` ends.
impl Drop for Place {
    fn drop(&mut self) {
        if let State::Running(child, _) = &mut self.state {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// Runs `settings.workers` copies of the program, each with `listener` as its standard input, and starts another for
/// each that dies. Returns when `stop` is set (the workers are then killed, with whatever they had in hand), when
/// every worker has ended with status 0, or with an error when the program cannot be started at all or does not get
/// past its start.
pub fn run(listener: &TcpListener, settings: &Settings, stop: &AtomicBool) -> io::Result<()> {
    if !(1..=MAX_WORKERS).contains(&settings.workers) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "supervisor: the number of workers is out of range"));
    }
    let mut places = Vec::new();
    for number in 1..=settings.workers {
        // The first start of each has to work: a program that is not there will not be there later.
        places.push(Place { number, state: State::Running(start(listener, settings)?, Instant::now()), history: History::default() });
    }
    while !stop.load(Ordering::SeqCst) {
        for place in &mut places {
            tend(place, listener, settings)?;
        }
        if places.iter().all(|place| matches!(place.state, State::Finished)) {
            return Ok(());
        }
        std::thread::sleep(TICK);
    }
    Ok(())
}

/// Starts a worker. The standard library gives it the standard streams and closes the supervisor's other
/// descriptors, so the socket is all that it inherits.
fn start(listener: &TcpListener, settings: &Settings) -> io::Result<Child> {
    let socket = OwnedFd::from(listener.try_clone()?);
    Command::new(&settings.program).args(&settings.args).stdin(Stdio::from(socket)).spawn()
}

fn tend(place: &mut Place, listener: &TcpListener, settings: &Settings) -> io::Result<()> {
    let (end, lived, how) = match &mut place.state {
        State::Finished => return Ok(()),
        State::Waiting(until) if Instant::now() < *until => return Ok(()),
        State::Waiting(_) => match start(listener, settings) {
            Ok(child) => {
                place.state = State::Running(child, Instant::now());
                return Ok(());
            }
            // It started before, so this is a shortage (no process or memory left): it passes.
            Err(error) => (End::Killed, Duration::ZERO, format!("could not be started: {error}")),
        },
        State::Running(child, since) => match child.try_wait()? {
            None => return Ok(()),
            Some(status) => (end_of(status), since.elapsed(), status.to_string()),
        },
    };
    let next = place.history.ended(end, lived);
    let number = place.number;
    match next {
        Next::Finished => {
            say(&format!("worker {number} has finished"));
            place.state = State::Finished;
        }
        Next::Again(wait) => {
            say(&format!("worker {number} died after {} ms ({how}); the next one starts in {} ms", lived.as_millis(), wait.as_millis()));
            place.state = State::Waiting(Instant::now() + wait);
        }
        Next::GiveUp => {
            place.state = State::Finished;
            return Err(io::Error::other(format!("supervisor: worker {number} does not start ({how})")));
        }
    }
    Ok(())
}

pub(crate) fn end_of(status: ExitStatus) -> End {
    match (status.signal(), status.code()) {
        (None, Some(code)) => End::Status(code),
        _ => End::Killed,
    }
}

/// A line on standard error. (Not `eprintln!`, which panics when nobody reads it any more.)
fn say(line: &str) {
    let _ = writeln!(io::stderr(), "supervisor: {line}");
}
