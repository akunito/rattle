use super::helper::{gate, settles};
use crate::dial::{dial, first, LOOKUPS, MAX_LOOKUPS};
use std::io;
use std::net::{SocketAddr, TcpListener};
use std::time::{Duration, Instant};

fn soon() -> Instant {
    Instant::now() + Duration::from_millis(50)
}

fn long() -> Instant {
    Instant::now() + Duration::from_secs(10)
}

/// The one test that looks names up, as it takes every place there is.
#[test]
fn slow_lookups_hold_up_names_until_their_deadline_and_addresses_not_at_all() {
    let port = |listener: &TcpListener| listener.local_addr().unwrap().port();
    let (by_address, by_name) = (TcpListener::bind("127.0.0.1:0").unwrap(), TcpListener::bind("localhost:0").unwrap());
    let (open, wait) = gate();
    let slow: Vec<_> = (0..MAX_LOOKUPS).map(|_| LOOKUPS.ask(wait.clone()).unwrap()).collect();
    settles(&LOOKUPS, (MAX_LOOKUPS, 0));
    dial("127.0.0.1", port(&by_address), long()).unwrap();
    assert_eq!(dial("localhost", port(&by_name), soon()).unwrap_err().kind(), io::ErrorKind::TimedOut);
    assert_eq!(LOOKUPS.load(), (MAX_LOOKUPS, 0));
    drop(open);
    settles(&LOOKUPS, (0, 0));
    dial("localhost", port(&by_name), long()).unwrap();
    drop(slow);
}

#[test]
fn an_address_that_refuses_is_followed_by_the_next() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let taken = listener.local_addr().unwrap();
    // Nothing ever listens on port 0.
    let refused = SocketAddr::from(([127, 0, 0, 1], 0));
    let stream = first(&[refused, taken], long()).unwrap();
    assert_eq!(stream.peer_addr().unwrap(), taken);
    let kind = first(&[refused], long()).unwrap_err().kind();
    assert!(!matches!(kind, io::ErrorKind::TimedOut | io::ErrorKind::NotFound), "{kind:?}");
    assert_eq!(first(&[], long()).unwrap_err().kind(), io::ErrorKind::NotFound);
    assert_eq!(first(&[taken], Instant::now()).unwrap_err().kind(), io::ErrorKind::TimedOut);
}
