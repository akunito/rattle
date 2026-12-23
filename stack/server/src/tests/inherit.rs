//! `inherited`, on descriptors made here. The `supervisor` crate tests it across two processes.

use crate::inherit::adopt;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::fd::AsFd;

#[test]
fn only_a_listening_socket_is_taken_as_a_listener() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let copy = adopt(listener.as_fd()).unwrap();
    assert_eq!(copy.local_addr().unwrap(), address);
    let mut client = TcpStream::connect(address).unwrap();
    let (mut accepted, _) = copy.accept().unwrap();
    client.write_all(b"x").unwrap();
    accepted.read_exact(&mut [0]).unwrap();
    // The two ends of a connection, and a file.
    assert!(adopt(client.as_fd()).is_err());
    assert!(adopt(accepted.as_fd()).is_err());
    assert!(adopt(std::fs::File::open("/dev/null").unwrap().as_fd()).is_err());
}
