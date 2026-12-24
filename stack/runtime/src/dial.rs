//! A blocking connection to a host by a deadline, for clients that hold their thread. It needs no `block_on`.
//!
//! Owns: looking the host up, with a limit on the lookups still running, and trying its addresses. Never absorbs:
//! what is said on the connection, or its timeouts after that. The system's lookup cannot be given a time limit, so it
//! runs on a helper thread; one that is too slow is left to finish alone.
//!
//! The properties, tested in `tests/dial.rs`: one deadline holds for the lookup and every address; no more than
//! `MAX_LOOKUPS` lookups run at once, and the next waits for one to end until its own deadline; an address written as
//! numbers needs no lookup, so slow ones do not hold it up; an address that refuses is followed by the next.

use std::io;
use std::net::{IpAddr, SocketAddr, TcpStream, ToSocketAddrs};
use std::time::Instant;

use crate::helper::Helpers;

/// The most lookups that run at once in this process.
pub const MAX_LOOKUPS: usize = 64;

pub(crate) static LOOKUPS: Helpers = Helpers::new(MAX_LOOKUPS);

/// Connects to `host`, a name or an address, trying each of its addresses in turn. The error is `TimedOut` at the
/// deadline, `NotFound` when the name has no address, and otherwise what the lookup or the last address gave.
pub fn dial(host: &str, port: u16, deadline: Instant) -> io::Result<TcpStream> {
    let addresses = match host.parse::<IpAddr>() {
        Ok(address) => vec![SocketAddr::new(address, port)],
        Err(_) => {
            let host = host.to_owned();
            LOOKUPS.ask(move || Ok((host.as_str(), port).to_socket_addrs()?.collect()))?.wait(deadline)?
        }
    };
    first(&addresses, deadline)
}

/// Connects to the first of these that takes it.
pub(crate) fn first(addresses: &[SocketAddr], deadline: Instant) -> io::Result<TcpStream> {
    let mut failed = io::ErrorKind::NotFound.into();
    for address in addresses {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(io::ErrorKind::TimedOut.into());
        }
        match TcpStream::connect_timeout(address, left) {
            Ok(stream) => return Ok(stream),
            Err(error) if error.kind() == io::ErrorKind::TimedOut => return Err(error),
            Err(error) => failed = error,
        }
    }
    Err(failed)
}
