//! The cipher suites of this crate (RFC 9846 appendix B.4), the order they are preferred in, and how much one key of
//! each may protect.
//!
//! | Suite | Number | Records under one key |
//! |---|---|---|
//! | `TLS_CHACHA20_POLY1305_SHA256` | 0x1303 | no limit before the sequence number ends (section 5.5) |
//! | `TLS_AES_128_GCM_SHA256` | 0x1301 | 2^24 here; section 5.5 allows 2^24.5 records of full size |
//! | `TLS_AES_256_GCM_SHA384` | 0x1302 | the same |
//!
//! **ChaCha20-Poly1305 comes first**, in the client's list and in the server's choice, whatever the client prefers:
//! it is made of additions, rotations and XORs, which take the same time everywhere. AES-GCM is for a peer that
//! has nothing else in common with us, the shorter key first: it is faster, and the key exchange (X25519 or P-256) is
//! about as strong as a key of 128 bits either way. `crypto` computes AES-GCM with no table and no branch on a secret
//! (AES on bit planes, GHASH with masked 64-bit multiplications), so its time depends on no secret where a 64-bit
//! multiplication takes the same time for every operand. That holds for today's x86-64 and arm64 processors. A
//! 32-bit processor or a WebAssembly engine may break it. No machine has checked the compiled code of any of them.
//!
//! The list is the same over TCP and over QUIC. How many packets one key may protect in QUIC is another number (RFC
//! 9001, section 6.6), which `http3` keeps. The hash of the third suite is SHA-384 ([`Suite::hash`]), so its
//! transcript hashes, its secrets and its `Finished` messages are 48 bytes and not 32.
//!
//! Status: plain Rust, tested. Not proved.

use crate::schedule::HashFunction;

/// A cipher suite of TLS 1.3 that this crate can use.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Suite {
    ChaCha20Poly1305,
    Aes128Gcm,
    Aes256Gcm,
}

const PREFERRED: [Suite; 3] = [Suite::ChaCha20Poly1305, Suite::Aes128Gcm, Suite::Aes256Gcm];

impl Suite {
    /// The suites that a connection offers or takes, the preferred one first.
    pub fn preferred() -> &'static [Suite] {
        &PREFERRED
    }

    /// The hash of the transcript and of the key schedule.
    pub fn hash(self) -> HashFunction {
        match self {
            Suite::ChaCha20Poly1305 | Suite::Aes128Gcm => HashFunction::Sha256,
            Suite::Aes256Gcm => HashFunction::Sha384,
        }
    }

    /// The number of the suite on the wire.
    pub fn id(self) -> u16 {
        match self {
            Suite::ChaCha20Poly1305 => 0x1303,
            Suite::Aes128Gcm => 0x1301,
            Suite::Aes256Gcm => 0x1302,
        }
    }

    /// The suite with this number, if it is one of ours.
    pub fn from_id(id: u16) -> Option<Suite> {
        PREFERRED.into_iter().find(|suite| suite.id() == id)
    }

    /// How many records one key may protect. Our own `KeyUpdate` comes before a write that would pass it.
    pub fn record_limit(self) -> u64 {
        match self {
            // "the record sequence number would wrap before the safety limit is reached" (section 5.5).
            Suite::ChaCha20Poly1305 => u64::MAX,
            // Section 5.5: 2^24.5 records of full size. The half power is left as room for the `KeyUpdate` itself
            // and for alerts, which are not counted.
            Suite::Aes128Gcm | Suite::Aes256Gcm => 1 << 24,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chacha20_is_preferred_and_each_suite_has_its_hash() {
        assert_eq!(Suite::preferred(), [Suite::ChaCha20Poly1305, Suite::Aes128Gcm, Suite::Aes256Gcm]);
        let lengths: Vec<usize> = Suite::preferred().iter().map(|suite| suite.hash().output_len()).collect();
        assert_eq!(lengths, [32, 32, 48]);
    }

    #[test]
    fn the_numbers_are_those_of_the_rfc_and_no_other_is_a_suite() {
        let known: Vec<(u16, Suite)> =
            (0..=u16::MAX).filter_map(|id| Suite::from_id(id).map(|suite| (id, suite))).collect();
        assert_eq!(known, [(0x1301, Suite::Aes128Gcm), (0x1302, Suite::Aes256Gcm), (0x1303, Suite::ChaCha20Poly1305)]);
        assert!(known.iter().all(|(id, suite)| suite.id() == *id));
    }

    #[test]
    fn one_key_of_aes_gcm_protects_fewer_records_than_the_rfc_allows() {
        // 2^24.5 is 23,726,566.4.
        for suite in [Suite::Aes128Gcm, Suite::Aes256Gcm] {
            assert_eq!(suite.record_limit(), 16_777_216);
            assert!(suite.record_limit() < 23_726_566);
        }
        assert_eq!(Suite::ChaCha20Poly1305.record_limit(), u64::MAX);
    }
}
