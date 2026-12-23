//! QUIC version 1: its packets, from bytes and to bytes, the recovery of those
//! that are lost, and the streams of a connection.
//!
//! | Module | RFC |
//! |---|---|
//! | `varint` | 9000 section 16: integers of 1, 2, 4 or 8 bytes |
//! | `number` | 9000 section 17.1: packet numbers cut to 1 to 4 bytes |
//! | `header` | 9000 section 17: what a datagram holds, before any key |
//! | `frame` | 9000 section 19: the frames in a packet's payload |
//! | `params` | 9000 section 18: transport parameters |
//! | `protect` | 9001 section 5: keys, sealing and opening packets |
//! | `streams` | 9000 sections 2 to 4: the streams of a connection and their limits |
//! | `receive`, `send` | 9000 sections 2.2, 3 and 4: the two parts of one stream |
//! | `marks` | which bytes of a stream arrived, or are lost, as one bit each |
//! | `acks` | 9000 section 13.2: which packets arrived, and when to say so |
//! | `ids` | 9000 sections 5.1 and 10.3: connection IDs and stateless resets |
//! | `path` | 9000 section 8: whether the peer is really at an address |
//! | `lifetime` | 9000 section 10: the idle timeout, closing and draining |
//! | `recovery` | 9002 sections 5 and 6: round-trip time, lost packets and probes |
//! | `congestion` | 9002 section 7: how much may be on its way at once |

pub mod acks;
pub mod congestion;
pub mod error;
pub mod frame;
pub mod header;
pub mod ids;
pub mod lifetime;
pub mod marks;
pub mod number;
pub mod params;
pub mod path;
pub mod protect;
pub mod receive;
pub mod recovery;
pub mod send;
pub mod streams;
pub mod varint;

/// Which end of a connection sent something.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Client,
    Server,
}

/// The version that this code speaks (RFC 9000 section 15).
pub const VERSION: u32 = 1;

/// The longest connection ID of version 1 (RFC 9000 section 17.2).
pub const MAX_CONNECTION_ID: usize = 20;
