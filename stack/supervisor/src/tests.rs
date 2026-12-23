//! The properties the crate doc claims: the rule for a dead worker as a function, and (with rustc) real workers that
//! abort in a handler, on a real socket.

use crate::{parse_args, End, History, Next, Settings, MAX_REFUSALS, MAX_WAIT};
use std::ffi::OsString;
use std::time::Duration;

fn words(text: &str) -> Vec<OsString> {
    text.split_whitespace().map(OsString::from).collect()
}

#[test]
fn the_command_line_is_read_and_the_rest_is_the_programs() {
    let settings = |workers, program: &str, args| Settings { program: program.into(), args: words(args), workers };
    assert_eq!(parse_args(&words("127.0.0.1:80 ./app")), Ok(("127.0.0.1:80".to_owned(), settings(1, "./app", ""))));
    assert_eq!(parse_args(&words("--workers 64 [::]:80 app --workers 3")), Ok(("[::]:80".to_owned(), settings(64, "app", "--workers 3"))));
    for bad in ["", "127.0.0.1:80", "--workers", "--workers 0 a b", "--workers 65 a b", "--workers x a b", "--workers 2 a", "--worker 2 a b"] {
        assert!(parse_args(&words(bad)).is_err(), "{bad}");
    }
}

const SOON: Duration = Duration::from_millis(1);

#[test]
fn a_worker_that_keeps_dying_waits_longer_up_to_a_second_and_never_for_good() {
    let mut history = History::default();
    let waits: Vec<u64> = (0..8)
        .map(|_| match history.ended(End::Killed, SOON) {
            Next::Again(wait) => wait.as_millis() as u64,
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(waits, [0, 50, 100, 200, 400, 800, 1000, 1000]);
    for _ in 0..1000 {
        assert_eq!(history.ended(End::Killed, SOON), Next::Again(MAX_WAIT));
    }
    // One that lived for a while was well.
    assert_eq!(history.ended(End::Killed, Duration::from_secs(5)), Next::Again(Duration::ZERO));
    assert_eq!(history.ended(End::Killed, SOON), Next::Again(Duration::from_millis(50)));
}

#[test]
fn only_a_worker_that_ends_by_itself_at_its_start_makes_the_supervisor_give_up() {
    let mut history = History::default();
    for _ in 1..MAX_REFUSALS {
        assert!(matches!(history.ended(End::Status(1), SOON), Next::Again(_)));
    }
    assert_eq!(history.ended(End::Status(1), SOON), Next::GiveUp);
    // A kill, or an end after the start, begins the count again.
    for other in [(End::Killed, SOON), (End::Status(1), Duration::from_secs(1))] {
        let mut history = History::default();
        for _ in 0..3 {
            for _ in 1..MAX_REFUSALS {
                assert!(matches!(history.ended(End::Status(1), SOON), Next::Again(_)));
            }
            assert!(matches!(history.ended(other.0, other.1), Next::Again(_)));
        }
    }
    assert_eq!(History::default().ended(End::Status(0), SOON), Next::Finished);
}

// These start programs with std::process::Command, which Rattle's std cannot do. `panic` is "abort" there and
// "unwind" under rustc, so the attribute keeps them under rustc only (stack/rattle.sh).
#[cfg(all(unix, panic = "unwind"))]
mod live;
