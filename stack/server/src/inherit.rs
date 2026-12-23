//! A listening socket from the process that started this one.
//!
//! A program built with Rattle aborts on a panic, so what keeps its port open meanwhile is another process that
//! holds the socket: the `supervisor` crate, or inetd with `wait` and systemd with `StandardInput=socket`.

use std::io::{self, ErrorKind};
use std::net::{TcpListener, TcpStream};
use std::os::fd::{AsFd, BorrowedFd};

/// The TCP listener that this process was given as its standard input, for `serve` or `Server::new`. An error when
/// the standard input is something else, a connected socket included.
///
/// The copies of a program that share one socket share its connections too, so `Stopper::stop` works in a process
/// that has the socket to itself: with others, the connection that should wake its `accept` may go to one of them,
/// and the stop then lasts until its deadline. The standard input stays open, so connections are queued, not refused,
/// for as long as the process lives.
pub fn inherited() -> io::Result<TcpListener> {
    adopt(io::stdin().as_fd())
}

pub(crate) fn adopt(descriptor: BorrowedFd) -> io::Result<TcpListener> {
    let socket = descriptor.try_clone_to_owned()?;
    if TcpStream::from(socket.try_clone()?).peer_addr().is_ok() {
        return Err(io::Error::new(ErrorKind::InvalidInput, "a connected socket, not a listening one"));
    }
    let listener = TcpListener::from(socket);
    // (Fails for what is no socket, and for one of another family.)
    listener.local_addr()?;
    Ok(listener)
}
