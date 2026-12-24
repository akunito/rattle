use crate::helper::Helpers;
use std::io;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const SOON: Duration = Duration::from_millis(10);
const LONG: Duration = Duration::from_secs(10);
/// Far more than a busy machine adds, and under half of what the planted bug in `controls.py` does.
const WELL_UNDER: Duration = Duration::from_secs(5);

/// Work that ends when the gate opens (its `Sender` is dropped).
pub(super) fn gate() -> (Sender<()>, impl Fn() -> io::Result<()> + Clone + Send + 'static) {
    let (open, closed) = channel::<()>();
    let closed: Arc<Mutex<Receiver<()>>> = Arc::new(Mutex::new(closed));
    // Every waiting thread sees the end of the channel, one after the other.
    let wait = move || {
        let _ = closed.lock().unwrap().recv();
        Ok(())
    };
    (open, wait)
}

/// Waits until this many threads run and this much is in the line.
pub(super) fn settles(helpers: &Helpers, load: (usize, usize)) {
    let end = Instant::now() + LONG;
    while helpers.load() != load {
        assert!(Instant::now() < end, "{:?} is not {load:?}", helpers.load());
        std::thread::yield_now();
    }
}

#[test]
fn slow_work_never_holds_more_threads_than_the_limit() {
    static HELPERS: Helpers = Helpers::new(4);
    let (open, wait) = gate();
    for _ in 0..100 {
        let start = Instant::now();
        let error = HELPERS.ask(wait.clone()).unwrap().wait(start + SOON).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
        assert!(start.elapsed() < WELL_UNDER, "it took {:?}", start.elapsed());
        let (running, waiting) = HELPERS.load();
        assert!(running <= 4, "{running} threads run");
        assert_eq!(waiting, 0, "work that was given up is still in the line");
    }
    assert_eq!(HELPERS.load(), (4, 0));
    drop(open);
    settles(&HELPERS, (0, 0));
    assert_eq!(HELPERS.ask(|| Ok(7)).unwrap().wait(Instant::now() + LONG).unwrap(), 7);
}

#[test]
fn an_answer_is_waited_for_only_until_its_deadline() {
    static HELPERS: Helpers = Helpers::new(1);
    let (open, wait) = gate();
    let start = Instant::now();
    let error = HELPERS.ask(wait).unwrap().wait(start + SOON).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::TimedOut);
    assert!((SOON..WELL_UNDER).contains(&start.elapsed()), "it took {:?}", start.elapsed());
    drop(open);
}

#[test]
fn work_that_waits_is_done_when_a_thread_is_free() {
    static HELPERS: Helpers = Helpers::new(1);
    let (open, wait) = gate();
    let first = HELPERS.ask(wait).unwrap();
    settles(&HELPERS, (1, 0));
    let second = HELPERS.ask(|| Ok(2)).unwrap();
    assert_eq!(HELPERS.load(), (1, 1));
    drop(open);
    assert_eq!(crate::block_on(crate::timeout(LONG, second)).unwrap().unwrap(), 2);
    first.wait(Instant::now() + LONG).unwrap();
}

#[test]
fn work_that_panics_fails_only_the_one_who_asked() {
    static HELPERS: Helpers = Helpers::new(1);
    let asked = HELPERS.ask(|| -> io::Result<()> { panic!("on purpose") }).unwrap();
    assert_eq!(asked.wait(Instant::now() + LONG).unwrap_err().kind(), io::ErrorKind::Other);
    assert_eq!(HELPERS.ask(|| Ok(3)).unwrap().wait(Instant::now() + LONG).unwrap(), 3);
}
