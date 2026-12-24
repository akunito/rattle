//! `Outbox`: the bytes that a connection has given and the socket has not taken yet, for the streams on both sides
//! (`stream::TlsStream` here, the server's in the `https` crate).
//!
//! - **Nothing is lost and nothing goes out twice.** What the socket took is never given again, what it did not take
//!   is kept, and the next `send` goes on from there: a write that timed out leaves no hole.
//! - **Where nobody knows how much went out, nothing follows.** Linux and macOS give the number of bytes when a write
//!   that timed out sent some of them. Windows gives only the error, and its documentation of `SO_SNDTIMEO` says that
//!   the connection must not be used after it. After such a write every `send` is an error.
//!
//! It knows no socket options: the caller sets the timeout of each write.

use std::io::{self, ErrorKind, Write};

/// The most bytes given to the socket in one `write`: the timeout of a socket counts each wait and not the whole
/// call on some systems.
const WRITE_SLICE: usize = 64 * 1024;

/// Whether a write that ended with `ErrorKind::TimedOut` sent nothing on this system (see the module doc).
pub const TIMED_OUT_WRITE_SENT_NOTHING: bool = !cfg!(windows);

/// See the module doc.
pub struct Outbox {
    /// Bytes for the socket that it has not taken yet, from `sent` on.
    bytes: Vec<u8>,
    sent: usize,
    /// Whether a write that timed out can be tried again.
    resumes: bool,
    /// A write timed out and nobody knows how much of it went out.
    cut: bool,
}

impl Outbox {
    /// `resumes`: [`TIMED_OUT_WRITE_SENT_NOTHING`], but for a socket that knows better.
    pub fn new(resumes: bool) -> Outbox {
        Outbox { bytes: Vec::new(), sent: 0, resumes, cut: false }
    }

    /// Adds `more`, then gives the socket all that waits. `arm` comes before each write and sets its timeout; its
    /// error ends the call.
    pub fn send<S: Write>(&mut self, more: &[u8], socket: &mut S, arm: impl Fn(&S) -> io::Result<()>) -> io::Result<()> {
        if self.cut {
            arm(socket)?;
            return Err(io::Error::new(ErrorKind::BrokenPipe, "tls: a write timed out, and the system does not say how much of it was sent"));
        }
        if self.sent == self.bytes.len() {
            self.bytes.clear();
            self.sent = 0;
        }
        self.bytes.extend_from_slice(more);
        while self.sent < self.bytes.len() {
            arm(socket)?;
            let end = self.bytes.len().min(self.sent + WRITE_SLICE);
            match socket.write(&self.bytes[self.sent..end]) {
                Ok(0) => return Err(ErrorKind::WriteZero.into()),
                Ok(n) => self.sent += n,
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(e) => {
                    self.cut = e.kind() == ErrorKind::TimedOut && !self.resumes;
                    return Err(e);
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A socket that answers each write as it is told: how many bytes it takes, or the error.
    struct Scripted {
        answers: Vec<Result<usize, ErrorKind>>,
        got: Vec<u8>,
    }

    impl Write for Scripted {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            let n = if self.answers.is_empty() { buf.len() } else { self.answers.remove(0)?.min(buf.len()) };
            self.got.extend_from_slice(&buf[..n]);
            Ok(n)
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    fn socket(answers: &[Result<usize, ErrorKind>]) -> Scripted {
        Scripted { answers: answers.to_vec(), got: Vec::new() }
    }

    fn send(outbox: &mut Outbox, more: &[u8], socket: &mut Scripted) -> Result<(), ErrorKind> {
        outbox.send(more, socket, |_| Ok(())).map_err(|e| e.kind())
    }

    #[test]
    fn what_the_socket_did_not_take_goes_first_and_once() {
        let mut socket = socket(&[Ok(2), Err(ErrorKind::Interrupted), Err(ErrorKind::TimedOut), Ok(1), Err(ErrorKind::WouldBlock)]);
        let mut outbox = Outbox::new(true);
        assert_eq!(send(&mut outbox, b"abcd", &mut socket), Err(ErrorKind::TimedOut));
        assert_eq!(send(&mut outbox, b"ef", &mut socket), Err(ErrorKind::WouldBlock));
        assert_eq!(socket.got, b"abc");
        assert_eq!(send(&mut outbox, b"", &mut socket), Ok(()));
        assert_eq!(send(&mut outbox, b"gh", &mut socket), Ok(()));
        assert_eq!(socket.got, b"abcdefgh");
    }

    #[test]
    fn nothing_follows_a_write_of_which_nobody_knows_how_much_was_sent() {
        let mut socket = socket(&[Ok(2), Err(ErrorKind::WouldBlock), Err(ErrorKind::TimedOut)]);
        let mut outbox = Outbox::new(false);
        // A socket that doesn't wait says `WouldBlock` and has sent nothing: that write goes on.
        assert_eq!(send(&mut outbox, b"abcd", &mut socket), Err(ErrorKind::WouldBlock));
        assert_eq!(send(&mut outbox, b"", &mut socket), Err(ErrorKind::TimedOut));
        assert_eq!(send(&mut outbox, b"", &mut socket), Err(ErrorKind::BrokenPipe));
        assert_eq!(send(&mut outbox, b"ef", &mut socket), Err(ErrorKind::BrokenPipe));
        assert_eq!(socket.got, b"ab");
        // A deadline that has passed is still the first thing to say.
        assert_eq!(outbox.send(b"", &mut socket, |_| Err(ErrorKind::TimedOut.into())).unwrap_err().kind(), ErrorKind::TimedOut);
    }

    #[test]
    fn each_write_is_armed_and_at_most_a_slice() {
        let armed = std::cell::Cell::new(0);
        let mut socket = socket(&[]);
        let bytes = vec![7; 2 * WRITE_SLICE + 1];
        Outbox::new(true).send(&bytes, &mut socket, |_| Ok(armed.set(armed.get() + 1))).unwrap();
        assert_eq!((armed.get(), socket.got == bytes), (3, true));
    }
}
