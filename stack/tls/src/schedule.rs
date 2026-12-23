//! The key schedule of TLS 1.3 (RFC 9846 section 7) and the transcript hash (section 4.1), for the cipher suites
//! `TLS_CHACHA20_POLY1305_SHA256`, `TLS_AES_128_GCM_SHA256` and `TLS_AES_256_GCM_SHA384`. The hash is SHA-256
//! (32 bytes) for the first two and SHA-384 (48 bytes) for the third, and every secret is as long as the hash. The
//! suite says which ([`Suite::hash`](crate::suite::Suite::hash)): [`EarlySecret`] and [`Transcript`] are started with
//! that [`HashFunction`], and what is made from them keeps it. The key is 32, 16 or 32 bytes, the IV 12.
//!
//! # The picture
//!
//! A handshake makes three secrets in a row, each from the one before and one new input (RFC 9846 figure 5):
//!
//! ```text
//!   0 --> [Extract] = EarlySecret            (no PSK: both inputs are zeros, as many as the hash is long)
//!             |  Derive-Secret(., "derived", "")
//!   ECDHE --> [Extract] = HandshakeSecret    ---> "c hs traffic" / "s hs traffic"  (hash: ..ServerHello)
//!             |  Derive-Secret(., "derived", "")
//!   0 --> [Extract] = MainSecret             ---> "c ap traffic" / "s ap traffic"  (hash: ..server Finished)
//! ```
//!
//! `[Extract]` is HKDF-Extract with the secret above as the salt. `Derive-Secret(S, L, M)` is
//! `HKDF-Expand-Label(S, L, Hash(M), Hash.length)`. A traffic secret then gives a [`Keys`] (`"key"`, `"iv"`, section
//! 7.3), a finished key (`"finished"`, section 4.5.3) and, after a key update, the next traffic secret (`"traffic
//! upd"`, section 7.2). The RFC's name "Main Secret" is "master secret" in the labels and in RFC 8448.
//!
//! # What the types do
//!
//! One type for each secret, and the step to the next consumes the one before: [`EarlySecret::into_handshake`]
//! takes `self`, so the early secret cannot be used again, and a handshake secret cannot be asked for application
//! traffic secrets, since only a [`MainSecret`] has that method. The order of the calls is the order of the picture.
//! RFC 9846 section 7.1 says a secret SHOULD be erased once everything is derived from it; consuming it is as
//! much as safe Rust can say. **The bytes are not wiped from memory** (that needs `unsafe` or a promise from the
//! compiler), as in the rest of the crate. No secret type prints its bytes (`Debug` shows `..`), none can be copied
//! or compared, and a secret is made only by the functions here (the tests have a back door).
//!
//! # Left out, on purpose
//!
//! No PSK, so no binder key, no early traffic secret and no early exporter (0-RTT and resumption are not in the
//! plan). The `exp master` and `res master` secrets are not made either: the plan has no exporters and no
//! tickets.
//!
//! # The transcript
//!
//! [`Transcript`] is a running hash of the handshake messages, each **with its 4 byte header** (type and 24 bit
//! length) and **without any record header**. `hash()` reads the hash so far and the transcript goes on. One case
//! is special (section 4.1): after a HelloRetryRequest, the first ClientHello is not hashed as it is but replaced
//! by a synthetic message `message_hash`: type 254, length 32 or 48, body `Hash(ClientHello1)`. The transcript is then
//! `message_hash || HelloRetryRequest || ClientHello2 || ServerHello ...`. [`Transcript::after_retry`] starts a
//! transcript that way from `Hash(ClientHello1)`: that hash is all a stateless server has to keep in its cookie
//! (section 4.3.2). [`Transcript::add`] refuses what is not one whole handshake message, and `message_hash`
//! itself, which only the constructor may make.
//!
//! # Bounds
//!
//! Every length is a constant of the hash: 32 or 48 bytes of hash or secret, 12 of IV, labels of at most 12 bytes
//! (`"c hs traffic"` is the longest), a context of nothing or of one hash. `expand_label` of `hkdf` and of
//! `hkdf_sha384` can only fail for a label over 249 bytes, a context over 255, an output over 255 hashes or a secret
//! shorter than the hash, so the calls below cannot fail and use `expect` with that reason. Every call is made in the
//! tests. The transcript counts bytes in a `u128` (inside `Sha256` and `Sha384`) and cannot overflow. A handshake
//! message is at most 2^24 + 3 bytes, a number that `add` never needs to hold.
//!
//! # Secrets, branches and indexes
//!
//! No branch and no index here depends on a secret. The branches are on the lengths and the type byte of a
//! message given to `add` (public), and on the verdict of `FinishedKey::verify`, which compares with
//! `crypto::ct::eq`. Nothing checks the timing by machine.
//!
//! Status: plain Rust, tested on the key schedule of RFC 8448 (sections 3, 5, 6 and 7: the simple handshake, the
//! HelloRetryRequest, client authentication and compatibility mode; all that has no PSK), on two sessions of
//! OpenSSL and on an independent HKDF in Python (see the README). RFC 8448 has no trace with SHA-384: that schedule is
//! tested on the Python values and by handshakes with OpenSSL. Not proved.

use crypto::hmac::{HmacSha256, HmacSha384};
use crypto::sha2::{Sha256, Sha384};
use crypto::{hkdf, hkdf_sha384};
use std::fmt;
use std::ops::Deref;

/// The length of the longer hash.
const MAX_HASH_LEN: usize = 48;

/// The hash of a cipher suite: of its transcript and in its HKDF.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HashFunction {
    Sha256,
    Sha384,
}

impl HashFunction {
    /// The length of the hash, of every secret, of a finished key and of the value in a `Finished` message.
    pub const fn output_len(self) -> usize {
        match self {
            HashFunction::Sha256 => 32,
            HashFunction::Sha384 => 48,
        }
    }
}

/// The length of a write key of ChaCha20-Poly1305 and of AES-256-GCM.
pub const KEY_LEN: usize = 32;
/// The length of a write key of AES-128-GCM.
pub const AES_128_KEY_LEN: usize = 16;
/// The length of a write IV of each cipher (the size of its nonce).
pub const IV_LEN: usize = 12;

/// 32 or 48 bytes that a hash function made: of a transcript or of the empty string, and, inside the types below, a
/// secret. It reads as a slice of just those bytes.
#[derive(Clone, Copy)]
pub struct Hash {
    bytes: [u8; MAX_HASH_LEN],
    function: HashFunction,
}

impl Hash {
    fn zeros(function: HashFunction) -> Hash {
        Hash { bytes: [0; MAX_HASH_LEN], function }
    }

    fn bytes_mut(&mut self) -> &mut [u8] {
        &mut self.bytes[..self.function.output_len()]
    }

    /// The bytes given, if they are as many as the hash is long.
    pub(crate) fn from_slice(function: HashFunction, given: &[u8]) -> Option<Hash> {
        if given.len() != function.output_len() {
            return None;
        }
        let mut hash = Hash::zeros(function);
        hash.bytes_mut().copy_from_slice(given);
        Some(hash)
    }
}

impl Deref for Hash {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        &self.bytes[..self.function.output_len()]
    }
}

/// Only the tests compare and print one: outside of them it may be a secret.
#[cfg(test)]
impl<T: AsRef<[u8]>> PartialEq<T> for Hash {
    fn eq(&self, other: &T) -> bool {
        self[..] == *other.as_ref()
    }
}

#[cfg(test)]
impl AsRef<[u8]> for Hash {
    fn as_ref(&self) -> &[u8] {
        self
    }
}

#[cfg(test)]
impl fmt::Debug for Hash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self[..].fmt(f)
    }
}

impl From<[u8; 32]> for Hash {
    fn from(given: [u8; 32]) -> Hash {
        let mut hash = Hash::zeros(HashFunction::Sha256);
        hash.bytes_mut().copy_from_slice(&given);
        hash
    }
}

impl From<[u8; 48]> for Hash {
    fn from(bytes: [u8; 48]) -> Hash {
        Hash { bytes, function: HashFunction::Sha384 }
    }
}

/// The `HandshakeType` of the synthetic message that stands for ClientHello1 after a HelloRetryRequest.
const MESSAGE_HASH: u8 = 254;
/// The length of the header of a handshake message: type and a 24 bit length.
const MESSAGE_HEADER: usize = 4;

const DERIVED: &[u8] = b"derived";
const CLIENT_HANDSHAKE_TRAFFIC: &[u8] = b"c hs traffic";
const SERVER_HANDSHAKE_TRAFFIC: &[u8] = b"s hs traffic";
const CLIENT_APPLICATION_TRAFFIC: &[u8] = b"c ap traffic";
const SERVER_APPLICATION_TRAFFIC: &[u8] = b"s ap traffic";
const FINISHED: &[u8] = b"finished";
const KEY: &[u8] = b"key";
const IV: &[u8] = b"iv";
const TRAFFIC_UPDATE: &[u8] = b"traffic upd";

/// What `HKDF-Expand-Label` cannot refuse here: see "Bounds" above.
const FIXED_LENGTHS: &str = "the lengths of the key schedule are fixed and within the limits of HKDF";

/// `HKDF-Expand-Label(secret, label, context, out.len())` with the hash function of the secret.
pub(crate) fn expand(secret: &Hash, label: &[u8], context: &[u8], out: &mut [u8]) {
    let done = match secret.function {
        HashFunction::Sha256 => hkdf::expand_label(secret, label, context, out),
        HashFunction::Sha384 => hkdf_sha384::expand_label(secret, label, context, out),
    };
    done.expect(FIXED_LENGTHS);
}

/// `HKDF-Expand-Label(secret, label, context, Hash.length)`.
pub(crate) fn expand_to_hash(secret: &Hash, label: &[u8], context: &[u8]) -> Hash {
    let mut out = Hash::zeros(secret.function);
    expand(secret, label, context, out.bytes_mut());
    out
}

/// `Derive-Secret(secret, label, Messages)` with the hash of the messages given (RFC 9846 section 7.1).
fn derive_secret(secret: &Hash, label: &[u8], transcript_hash: &Hash) -> Hash {
    expand_to_hash(secret, label, transcript_hash)
}

/// `HKDF-Extract(salt, ikm)` with the hash function of the salt.
fn extract(salt: &Hash, ikm: &[u8]) -> Hash {
    match salt.function {
        HashFunction::Sha256 => hkdf::extract(salt, ikm).into(),
        HashFunction::Sha384 => hkdf_sha384::extract(salt, ikm).into(),
    }
}

/// The hash of the empty string, the context of the `derived` secrets.
fn empty_hash(function: HashFunction) -> Hash {
    Running::new(function).finish()
}

/// The hash of bytes that come in pieces.
#[derive(Clone)]
enum Running {
    Sha256(Sha256),
    Sha384(Sha384),
}

impl Running {
    fn new(function: HashFunction) -> Running {
        match function {
            HashFunction::Sha256 => Running::Sha256(Sha256::new()),
            HashFunction::Sha384 => Running::Sha384(Sha384::new()),
        }
    }

    fn update(&mut self, bytes: &[u8]) {
        match self {
            Running::Sha256(hash) => hash.update(bytes),
            Running::Sha384(hash) => hash.update(bytes),
        }
    }

    fn finish(self) -> Hash {
        match self {
            Running::Sha256(hash) => hash.finish().into(),
            Running::Sha384(hash) => hash.finish().into(),
        }
    }
}

/// Why a message was not added to a transcript.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TranscriptError {
    /// Fewer than 4 bytes, or the 24 bit length in the header is not the number of bytes after the header.
    /// What was given is not one whole handshake message (a record, or a body without its header).
    NotOneMessage,
    /// The type is 254, `message_hash`: only [`Transcript::after_retry`] may make that one.
    MessageHashType,
}

impl fmt::Display for TranscriptError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TranscriptError::NotOneMessage => write!(f, "not exactly one handshake message with its header"),
            TranscriptError::MessageHashType => write!(f, "the message_hash message is made by the transcript itself"),
        }
    }
}

impl std::error::Error for TranscriptError {}

/// The hash of the handshake messages so far (RFC 9846 section 4.1).
#[derive(Clone)]
pub struct Transcript {
    hash: Running,
}

impl Transcript {
    /// An empty transcript: the start of a handshake without a HelloRetryRequest.
    pub fn new(function: HashFunction) -> Transcript {
        Transcript { hash: Running::new(function) }
    }

    /// The transcript of a handshake after a HelloRetryRequest, given `Hash(ClientHello1)`: it holds the synthetic
    /// message `message_hash || 00 00 length || hash`. Add the HelloRetryRequest, then ClientHello2, and so on.
    pub fn after_retry(client_hello_1_hash: &Hash) -> Transcript {
        let mut hash = Running::new(client_hello_1_hash.function);
        // (32 or 48)
        hash.update(&[MESSAGE_HASH, 0, 0, client_hello_1_hash.len() as u8]);
        hash.update(client_hello_1_hash);
        Transcript { hash }
    }

    /// [`Transcript::after_retry`] for a ClientHello1 that is at hand: `message` is the whole message, with its
    /// 4 byte header, and must be exactly one handshake message (and not a `message_hash`).
    pub fn after_retry_of(function: HashFunction, client_hello_1: &[u8]) -> Result<Transcript, TranscriptError> {
        check_message(client_hello_1)?;
        let mut hash = Running::new(function);
        hash.update(client_hello_1);
        Ok(Transcript::after_retry(&hash.finish()))
    }

    /// Adds one handshake message: its type, its 24 bit length and its body, and nothing of the record around it.
    pub fn add(&mut self, message: &[u8]) -> Result<(), TranscriptError> {
        check_message(message)?;
        self.hash.update(message);
        Ok(())
    }

    /// The hash of everything added so far. The transcript is not changed and can be added to.
    pub fn hash(&self) -> Hash {
        self.hash.clone().finish()
    }
}

/// One whole handshake message, and not `message_hash`.
fn check_message(message: &[u8]) -> Result<(), TranscriptError> {
    let Some(body) = message.len().checked_sub(MESSAGE_HEADER) else {
        return Err(TranscriptError::NotOneMessage);
    };
    let declared = (usize::from(message[1]) << 16) | (usize::from(message[2]) << 8) | usize::from(message[3]);
    if declared != body {
        return Err(TranscriptError::NotOneMessage);
    }
    if message[0] == MESSAGE_HASH {
        return Err(TranscriptError::MessageHashType);
    }
    Ok(())
}

/// The secret that starts the schedule: `HKDF-Extract(0, 0)`, since there is no PSK.
pub struct EarlySecret(Hash);

impl EarlySecret {
    /// The early secret of a handshake without a PSK, for a suite with this hash.
    pub fn without_psk(function: HashFunction) -> EarlySecret {
        let zeros = Hash::zeros(function);
        EarlySecret(extract(&zeros, &zeros))
    }

    /// Mixes in the shared secret of the key exchange (32 bytes for X25519 and for P-256) and gives the handshake
    /// secret. The early secret is used up.
    ///
    /// The caller must have refused an all-zero X25519 result before: RFC 9846 section 7.4.2 says an
    /// implementation "MUST check whether the computed Diffie-Hellman shared secret is the all-zero value and
    /// abort if so" (RFC 7748 section 6.1). `crypto::x25519::shared_secret` does that and returns
    /// `Error::LowOrderPoint`, and a secret that comes from anywhere else has to pass the same check. This
    /// function does not look at the value.
    pub fn into_handshake(self, shared_secret: &[u8; 32]) -> HandshakeSecret {
        let salt = derive_secret(&self.0, DERIVED, &empty_hash(self.0.function));
        HandshakeSecret(extract(&salt, shared_secret))
    }
}

/// The secret of the handshake, which the handshake traffic secrets come from.
pub struct HandshakeSecret(Hash);

impl HandshakeSecret {
    /// `client_handshake_traffic_secret`: `hash` is the transcript hash from ClientHello to ServerHello.
    pub fn client_traffic(&self, hash: &Hash) -> TrafficSecret {
        TrafficSecret(derive_secret(&self.0, CLIENT_HANDSHAKE_TRAFFIC, hash))
    }

    /// `server_handshake_traffic_secret`: `hash` is the transcript hash from ClientHello to ServerHello.
    pub fn server_traffic(&self, hash: &Hash) -> TrafficSecret {
        TrafficSecret(derive_secret(&self.0, SERVER_HANDSHAKE_TRAFFIC, hash))
    }

    /// The main secret. The handshake secret is used up.
    pub fn into_main(self) -> MainSecret {
        let salt = derive_secret(&self.0, DERIVED, &empty_hash(self.0.function));
        MainSecret(extract(&salt, &Hash::zeros(self.0.function)))
    }
}

/// The main secret ("master" in the labels), which the application traffic secrets come from.
pub struct MainSecret(Hash);

impl MainSecret {
    /// `client_application_traffic_secret_0`: `hash` is the transcript hash from ClientHello to the server's
    /// Finished.
    pub fn client_traffic(&self, hash: &Hash) -> TrafficSecret {
        TrafficSecret(derive_secret(&self.0, CLIENT_APPLICATION_TRAFFIC, hash))
    }

    /// `server_application_traffic_secret_0`: `hash` is the transcript hash from ClientHello to the server's
    /// Finished.
    pub fn server_traffic(&self, hash: &Hash) -> TrafficSecret {
        TrafficSecret(derive_secret(&self.0, SERVER_APPLICATION_TRAFFIC, hash))
    }
}

/// A traffic secret of one side and one phase (handshake, or application data of one generation).
pub struct TrafficSecret(Hash);

impl TrafficSecret {
    /// The key and IV of ChaCha20-Poly1305 or AES-256-GCM for the records of this secret (section 7.3). Sequence
    /// numbers start at 0 with them.
    pub fn keys(&self) -> Keys {
        let mut key = [0u8; KEY_LEN];
        let mut iv = [0u8; IV_LEN];
        expand(&self.0, KEY, &[], &mut key);
        expand(&self.0, IV, &[], &mut iv);
        Keys { key, iv }
    }

    /// As [`keys`](TrafficSecret::keys), for AES-128-GCM. The length of the output is part of what is hashed, so this
    /// key is not a prefix of the other.
    pub fn aes_128_keys(&self) -> Aes128Keys {
        let mut key = [0u8; AES_128_KEY_LEN];
        let mut iv = [0u8; IV_LEN];
        expand(&self.0, KEY, &[], &mut key);
        expand(&self.0, IV, &[], &mut iv);
        Aes128Keys { key, iv }
    }

    /// The key that signs this side's Finished (section 4.5.3): from the handshake traffic secret.
    pub fn finished_key(&self) -> FinishedKey {
        FinishedKey(expand_to_hash(&self.0, FINISHED, &[]))
    }

    /// The traffic secret after a key update (section 7.2). This one is not used up: the caller decides when to
    /// stop using it, and the sequence number of the new keys starts at 0.
    pub fn next(&self) -> TrafficSecret {
        TrafficSecret(expand_to_hash(&self.0, TRAFFIC_UPDATE, &[]))
    }

    /// A secret from 32 or 48 bytes, for the tests.
    #[cfg(test)]
    pub(crate) fn from_bytes(bytes: impl Into<Hash>) -> TrafficSecret {
        TrafficSecret(bytes.into())
    }

    /// The 32 or 48 bytes: QUIC derives its packet keys from them with labels of its own (RFC 9001 section 5.1).
    pub(crate) fn bytes(&self) -> &Hash {
        &self.0
    }
}

/// The write key and write IV of one direction and one phase, for ChaCha20-Poly1305 or AES-256-GCM.
pub struct Keys {
    pub(crate) key: [u8; KEY_LEN],
    pub(crate) iv: [u8; IV_LEN],
}

/// The write key and write IV of one direction and one phase, for AES-128-GCM.
pub struct Aes128Keys {
    pub(crate) key: [u8; AES_128_KEY_LEN],
    pub(crate) iv: [u8; IV_LEN],
}

/// The key of a side's Finished message.
pub struct FinishedKey(Hash);

impl FinishedKey {
    /// `verify_data = HMAC(finished_key, transcript_hash)`, where `hash` is the transcript hash up to but not
    /// including the Finished message itself (section 4.5.3).
    pub fn verify_data(&self, hash: &Hash) -> Hash {
        match self.0.function {
            HashFunction::Sha256 => {
                let mut mac = HmacSha256::new(&self.0);
                mac.update(hash);
                mac.finish().into()
            }
            HashFunction::Sha384 => {
                let mut mac = HmacSha384::new(&self.0);
                mac.update(hash);
                mac.finish().into()
            }
        }
    }

    /// Whether `given` is the verify data for `hash`: every byte, compared in constant time. A shorter or
    /// longer `given` is false.
    pub fn verify(&self, hash: &Hash, given: &[u8]) -> bool {
        match self.0.function {
            HashFunction::Sha256 => {
                let mut mac = HmacSha256::new(&self.0);
                mac.update(hash);
                mac.verify(given)
            }
            HashFunction::Sha384 => {
                let mut mac = HmacSha384::new(&self.0);
                mac.update(hash);
                mac.verify(given)
            }
        }
    }
}

macro_rules! no_bytes_in_debug {
    ($($name:ident),*) => {$(
        impl fmt::Debug for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, concat!(stringify!($name), "(..)"))
            }
        }
    )*};
}

no_bytes_in_debug!(EarlySecret, HandshakeSecret, MainSecret, TrafficSecret, Keys, Aes128Keys, FinishedKey);

#[cfg(test)]
mod tests {
    use super::HashFunction::{Sha256, Sha384};
    use super::*;
    use crate::rfc8448::ITEMS;
    use crate::rfc8448_vectors::{Trace, TRACE_3, TRACE_5, TRACE_6, TRACE_7};
    use crate::testing::{unhex, unhex32};
    use crypto::hmac::hmac_sha256;

    /// SHA-256, as the type that the schedule takes.
    fn sha256(bytes: &[u8]) -> Hash {
        crypto::sha2::sha256(bytes).into()
    }

    fn counted<const N: usize>(from: u8) -> [u8; N] {
        std::array::from_fn(|i| from + i as u8)
    }

    const TRACES: [&Trace; 4] = [&TRACE_3, &TRACE_5, &TRACE_6, &TRACE_7];

    /// `Transcript-Hash` by its definition: SHA-256 of the messages one after the other.
    fn hash_of(messages: &[Vec<u8>]) -> Hash {
        sha256(&messages.concat())
    }

    /// The handshake messages of a trace in the order of the transcript, each with its name: the handshake
    /// records of the section in `rfc8448.rs`, cut into messages by their headers. A NewSessionTicket (type 4)
    /// comes after the handshake and is not in the transcript. The hellos of a retry are `ClientHello1`,
    /// `HelloRetryRequest` and `ClientHello2` (section 5), and a Certificate, CertificateVerify or Finished is
    /// named for the side that sent it.
    fn messages(trace: &Trace) -> Vec<(String, Vec<u8>)> {
        let mut out: Vec<(String, Vec<u8>)> = Vec::new();
        let retry = trace.section == 5;
        for item in ITEMS.iter().filter(|i| i.section == trace.section && i.kind == "handshake") {
            let mut rest = &unhex(item.payload)[..];
            while !rest.is_empty() {
                let length = (usize::from(rest[1]) << 16) | (usize::from(rest[2]) << 8) | usize::from(rest[3]);
                let (message, after) = rest.split_at(4 + length);
                rest = after;
                let side = if item.from == "client" { "client" } else { "server" };
                let hellos = out.iter().filter(|(n, _)| n.starts_with("ClientHello")).count();
                let name = match message[0] {
                    1 if retry => format!("ClientHello{}", hellos + 1),
                    1 => "ClientHello".to_string(),
                    2 if retry && hellos == 1 => "HelloRetryRequest".to_string(),
                    2 => "ServerHello".to_string(),
                    4 => continue,
                    8 => "EncryptedExtensions".to_string(),
                    13 => "CertificateRequest".to_string(),
                    11 => format!("{side} Certificate"),
                    15 => format!("{side} CertificateVerify"),
                    20 => format!("{side} Finished"),
                    other => panic!("{}: a message of type {other}", trace.name),
                };
                out.push((name, message.to_vec()));
            }
        }
        out
    }

    /// The messages of a trace by name.
    fn message(trace: &Trace, name: &str) -> Vec<u8> {
        let found = messages(trace).into_iter().find(|(n, _)| n == name);
        found.unwrap_or_else(|| panic!("{} has no {name}", trace.name)).1
    }

    fn has(trace: &Trace, name: &str) -> bool {
        messages(trace).iter().any(|(n, _)| n == name)
    }

    /// The messages from the start to the one called `last`, as the transcript has them. After a
    /// HelloRetryRequest, ClientHello1 is the `message_hash` message.
    fn up_to(trace: &Trace, last: &str) -> Vec<Vec<u8>> {
        let mut out = Vec::new();
        for (name, bytes) in messages(trace) {
            if name == "ClientHello1" {
                out.push([&[254u8, 0, 0, 32][..], &sha256(&bytes)].concat());
            } else {
                out.push(bytes);
            }
            if name == last {
                return out;
            }
        }
        panic!("{} has no {last}", trace.name);
    }

    #[test]
    fn the_secrets_match_rfc_8448_and_an_independent_implementation() {
        for trace in TRACES {
            let name = trace.name;
            let early = EarlySecret::without_psk(Sha256);
            assert_eq!(early.0, unhex32(trace.early), "{name}: early secret");
            let derived = derive_secret(&early.0, DERIVED, &empty_hash(Sha256));
            assert_eq!(derived, unhex32(trace.derived_for_handshake), "{name}: derived");
            let handshake = early.into_handshake(&unhex32(trace.ecdhe));
            assert_eq!(handshake.0, unhex32(trace.handshake), "{name}: handshake secret");
            let hash = unhex32(trace.hash_to_server_hello).into();
            let client = handshake.client_traffic(&hash);
            assert_eq!(client.0, unhex32(trace.client_handshake_traffic), "{name}: c hs traffic");
            let server = handshake.server_traffic(&hash);
            assert_eq!(server.0, unhex32(trace.server_handshake_traffic), "{name}: s hs traffic");
            let derived = derive_secret(&handshake.0, DERIVED, &empty_hash(Sha256));
            assert_eq!(derived, unhex32(trace.derived_for_main), "{name}: derived");
            let main = handshake.into_main();
            assert_eq!(main.0, unhex32(trace.main), "{name}: main secret");
            let hash = unhex32(trace.hash_to_server_finished).into();
            assert_eq!(main.client_traffic(&hash).0, unhex32(trace.client_application_traffic), "{name}: c ap traffic");
            assert_eq!(main.server_traffic(&hash).0, unhex32(trace.server_application_traffic), "{name}: s ap traffic");
        }
        // The same chain with made-up inputs (a second implementation in Python): shared secret 100..131, and
        // two made-up transcript hashes.
        let early = EarlySecret::without_psk(Sha256);
        let shared = unhex32("6465666768696a6b6c6d6e6f707172737475767778797a7b7c7d7e7f80818283");
        let handshake = early.into_handshake(&shared);
        assert_eq!(handshake.0, unhex32("8476b20ec304f74c4922ea9dbaef5f2be9eddf9b5affed2950cda9614cc2baad"));
        let one = sha256(b"hello transcript one");
        let client = unhex32("ee0d0d4ce82b6a6b6174bec9740d75b2605862aa38d5a91a28161f8fb1b5b289");
        assert_eq!(handshake.client_traffic(&one).0, client);
        let server = unhex32("4e75d6bbfeeff6c3480fdbf9ab22652d5d1636beb34cebd5add38c4f48827993");
        assert_eq!(handshake.server_traffic(&one).0, server);
        let main = handshake.into_main();
        assert_eq!(main.0, unhex32("fc6baf7fb2e361288f8ea67f4ba07675de9f697ed4e203e526984e099f751880"));
        let two = sha256(b"hello transcript two");
        let client = unhex32("720f8046fa9f7bf8045b3ad5d2a179d0379f549bc2e2b654b7e115f5a8640dac");
        assert_eq!(main.client_traffic(&two).0, client);
        let server = unhex32("d93644ad79f663817315f8ad0311fcc9f8d13eee3a0d9ff7a2b5d78e31fa65a5");
        assert_eq!(main.server_traffic(&two).0, server);
    }

    #[test]
    fn transcripts_hash_to_the_values_of_rfc_8448_and_the_retry_to_an_independent_implementation() {
        for trace in TRACES {
            let name = trace.name;
            let mut transcript = if has(trace, "ClientHello1") {
                Transcript::after_retry_of(Sha256, &message(trace, "ClientHello1")).expect("one message")
            } else {
                Transcript::new(Sha256)
            };
            let first = if has(trace, "ClientHello1") { "HelloRetryRequest" } else { "ClientHello" };
            let mut order = vec![first];
            if has(trace, "ClientHello1") {
                order.push("ClientHello2");
            }
            order.push("ServerHello");
            for label in order {
                transcript.add(&message(trace, label)).expect("one message");
            }
            let to_server_hello = hex_of(&transcript.hash());
            assert_eq!(to_server_hello, trace.hash_to_server_hello, "{name}: ClientHello..ServerHello");
            // The same by the definition: the messages, joined, with message_hash for ClientHello1.
            let by_definition = hash_of(&up_to(trace, "ServerHello"));
            assert_eq!(by_definition, unhex32(trace.hash_to_server_hello), "{name}: by definition");
            let flight = ["EncryptedExtensions", "CertificateRequest", "server Certificate"];
            for label in flight.iter().chain(&["server CertificateVerify", "server Finished"]) {
                if has(trace, label) {
                    transcript.add(&message(trace, label)).expect("one message");
                }
            }
            assert_eq!(hex_of(&transcript.hash()), trace.hash_to_server_finished, "{name}: to server Finished");
            let by_definition = hash_of(&up_to(trace, "server Finished"));
            assert_eq!(by_definition, unhex32(trace.hash_to_server_finished), "{name}: by definition");
        }
        // A second implementation in Python (`hmac`, `hashlib`):
        // Hash(message_hash header || Hash(ClientHello1) || HelloRetryRequest || ClientHello2).
        let ch1 = message_of(1, &[b'a'; 10]);
        let hrr = message_of(2, &[b'b'; 20]);
        let ch2 = message_of(1, &[b'c'; 30]);
        let want = unhex32("e9640e410b6611ef2ad679503baa7cf8a2d137d5be923f22a69a32e16784e400");
        assert_eq!(sha256(&ch1), unhex32("bdb82b9c2980b58951df4f477ec831c476f69d8d17b21943aa6b27e8382e0807"));
        let mut from_message = Transcript::after_retry_of(Sha256, &ch1).expect("one message");
        from_message.add(&hrr).expect("one message");
        from_message.add(&ch2).expect("one message");
        assert_eq!(from_message.hash(), want);
        // A server that kept only the hash gets the same.
        let mut from_hash = Transcript::after_retry(&sha256(&ch1));
        from_hash.add(&hrr).expect("one message");
        from_hash.add(&ch2).expect("one message");
        assert_eq!(from_hash.hash(), want);
        // Without the retry the first ClientHello is hashed as it is, and the hash differs.
        let mut plain = Transcript::new(Sha256);
        for m in [&ch1, &hrr, &ch2] {
            plain.add(m).expect("one message");
        }
        assert_ne!(plain.hash(), want);
        assert_eq!(plain.hash(), sha256(&[ch1, hrr, ch2].concat()));
    }

    fn hex_of(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    #[test]
    fn rfc_8448_finished_keys_and_verify_data() {
        for trace in TRACES {
            let name = trace.name;
            let server = TrafficSecret::from_bytes(unhex32(trace.server_handshake_traffic));
            let client = TrafficSecret::from_bytes(unhex32(trace.client_handshake_traffic));
            assert_eq!(server.finished_key().0, unhex32(trace.server_finished_key), "{name}: server finished key");
            assert_eq!(client.finished_key().0, unhex32(trace.client_finished_key), "{name}: client finished key");
            // The server's Finished covers everything before it; the client's, everything before it too.
            let to_certificate_verify = hash_of(&up_to(trace, "server CertificateVerify"));
            let data = server.finished_key().verify_data(&to_certificate_verify);
            assert_eq!(data, unhex32(trace.server_verify_data), "{name}");
            let in_message = message(trace, "server Finished");
            assert_eq!(in_message[4..], unhex32(trace.server_verify_data)[..], "{name}: the RFC's message");
            let client_cv = "client CertificateVerify";
            let last = if has(trace, client_cv) { client_cv } else { "server Finished" };
            let before_client_finished = hash_of(&up_to(trace, last));
            let data = client.finished_key().verify_data(&before_client_finished);
            assert_eq!(data, unhex32(trace.client_verify_data), "{name}");
            let in_message = message(trace, "client Finished");
            assert_eq!(in_message[4..], unhex32(trace.client_verify_data)[..], "{name}: the RFC's message");
        }
    }

    #[test]
    fn rfc_8448_write_ivs_and_keys() {
        // The RFC's traces use AES-128-GCM: the IV is 12 bytes as ours, the key 16 bytes, not 32. The key is made
        // by the same function with another length, so that is what is compared.
        for trace in TRACES {
            for (what, secret, key, iv) in trace.keys {
                let secret = unhex32(secret).into();
                let mut got_iv = [0u8; IV_LEN];
                expand(&secret, IV, &[], &mut got_iv);
                assert_eq!(got_iv[..], unhex(iv)[..], "{}: {what} iv", trace.name);
                let mut got_key = [0u8; 16];
                expand(&secret, KEY, &[], &mut got_key);
                assert_eq!(got_key[..], unhex(key)[..], "{}: {what} key", trace.name);
            }
        }
    }

    #[test]
    fn keys_and_the_next_secret_match_an_independent_implementation() {
        // Made by a second implementation in Python (`hmac`, `hashlib`), for the secret 00 01 02 .. 1f.
        let secret = TrafficSecret::from_bytes(counted::<32>(0));
        let keys = secret.keys();
        assert_eq!(keys.key, unhex32("2ffbc449e87844051c7768f61ffd8ad070830f01ec2c520ef65f08e8296dffa0"));
        assert_eq!(keys.iv[..], unhex("2f41c846a431a163814bcd71")[..]);
        assert_eq!(secret.next().0, unhex32("2cecd0a17506ef5fa73edc062d6e7b5397cf074ec1b4d8f99a120772932f0b45"));
        // The next secret has its own keys, and the one after it again.
        assert_ne!(secret.next().keys().key, keys.key);
        assert_ne!(secret.next().next().0, secret.next().0);
    }

    fn message_of(kind: u8, body: &[u8]) -> Vec<u8> {
        let mut out = vec![kind, (body.len() >> 16) as u8, (body.len() >> 8) as u8, body.len() as u8];
        out.extend_from_slice(body);
        out
    }

    #[test]
    fn reading_the_hash_leaves_the_transcript_to_go_on_and_copies_are_apart() {
        let a = message_of(1, &[1; 100]);
        let b = message_of(2, &[2; 200]);
        let mut transcript = Transcript::new(Sha256);
        assert_eq!(transcript.hash(), empty_hash(Sha256));
        transcript.add(&a).expect("one message");
        let after_a = transcript.hash();
        assert_eq!(transcript.hash(), after_a, "reading twice gives the same");
        assert_eq!(after_a, sha256(&a));
        let copy = transcript.clone();
        transcript.add(&b).expect("one message");
        assert_eq!(transcript.hash(), sha256(&[a.clone(), b].concat()));
        assert_eq!(copy.hash(), after_a, "a copy does not see what is added later");
    }

    #[test]
    fn only_one_whole_handshake_message_is_added() {
        let good = message_of(11, &[7; 300]);
        let mut transcript = Transcript::new(Sha256);
        assert_eq!(transcript.add(&good), Ok(()));
        // A body of more than 65,535 bytes has a length in all three bytes.
        assert_eq!(Transcript::new(Sha256).add(&message_of(11, &vec![3; 70_000])), Ok(()));
        let before = transcript.hash();
        // No header, a cut header, a length that is too small or too large, a message and a byte more, two messages.
        let mut bad: Vec<Vec<u8>> = vec![vec![], vec![11], vec![11, 0, 0], good[..good.len() - 1].to_vec()];
        bad.push([&good[..], &[0][..]].concat());
        bad.push([good.clone(), good.clone()].concat());
        bad.push(vec![11, 0, 0, 1]);
        bad.push(vec![11, 0, 1, 0, 5]);
        bad.push(vec![11, 1, 0, 0, 5]);
        for m in &bad {
            assert_eq!(transcript.add(m), Err(TranscriptError::NotOneMessage), "{m:?}");
        }
        assert_eq!(transcript.hash(), before, "a refused message left no trace");
        // An empty body is fine when the length says 0.
        assert_eq!(transcript.add(&[24, 0, 0, 0]), Ok(()));
        let kept = transcript.hash();
        // message_hash (254) is made by the transcript only.
        assert_eq!(transcript.add(&message_of(254, &[0; 32])), Err(TranscriptError::MessageHashType));
        assert_eq!(transcript.hash(), kept, "a refused message left no trace");
        let hashed = Transcript::after_retry_of(Sha256, &message_of(254, &[0; 32]));
        assert_eq!(hashed.err(), Some(TranscriptError::MessageHashType));
        assert_eq!(Transcript::after_retry_of(Sha256, &[1, 0, 0, 5]).err(), Some(TranscriptError::NotOneMessage));
    }

    /// The values that `sha384_vectors.py` prints: a second implementation, since RFC 8448 has no trace with SHA-384.
    #[test]
    fn the_schedule_with_sha_384_matches_an_independent_implementation() {
        let sha384 = |bytes: &[u8]| Hash::from(crypto::sha2::sha384(bytes));
        let early = EarlySecret::without_psk(Sha384);
        assert_eq!(
            early.0,
            unhex(
                "7ee8206f5570023e6dc7519eb1073bc4e791ad37b5c382aa\
                 10ba18e2357e716971f9362f2c2fe2a76bfd78dfec4ea9b5"
            )
        );
        let handshake = early.into_handshake(&counted(100));
        assert_eq!(
            handshake.0,
            unhex(
                "81c801b05757b333adba11b17291c8b834aace5b3a4fce4b\
                 e87bba54c7fa2a381ba4b38cce3c159e2ac594b5a411144a"
            )
        );
        let one = sha384(b"hello transcript one");
        assert_eq!(
            handshake.client_traffic(&one).0,
            unhex(
                "be00746a7e32923d075c7fe2fdd2e39f335e2bdc60e980e7\
                 62171808ebb2a2ee1a1e21f97c9ea6b5ba799ee4fbf3096e"
            )
        );
        assert_eq!(
            handshake.server_traffic(&one).0,
            unhex(
                "80d8c753ec76b054f4bb824ecd64739e763a6d13510afd0f\
                 bf4181474eb97c49307765bb2f75bee051dcdf6770c83e15"
            )
        );
        let main = handshake.into_main();
        assert_eq!(
            main.0,
            unhex(
                "99be8293fd7ffed0db6eceb1eb64b15a22cc7efbc158ec95\
                 1b4c72f25ad9bba357f417fcac4a7706f20a21bb1af81a51"
            )
        );
        let two = sha384(b"hello transcript two");
        assert_eq!(
            main.client_traffic(&two).0,
            unhex(
                "01bf59f7407225b89dfc5e0536122ba435ae1877ff9f045e\
                 d800eb7ac3c90112ec921002d30c22a7406ee1e7030b381a"
            )
        );
        assert_eq!(
            main.server_traffic(&two).0,
            unhex(
                "0e0890a3fa31096e5f4afc33d750d9c9cd8c96d74ab6ee1a\
                 e9152bfecd8bf06120ff146af76dcf37eb478a72cda9a362"
            )
        );

        let secret = TrafficSecret::from_bytes(counted::<48>(0));
        let Keys { key, iv } = secret.keys();
        assert_eq!(key[..], unhex("6877d022f1c61d24ebb7487c16752d9a4798e40431c75b39320e537c90e23225")[..]);
        assert_eq!(iv[..], unhex("42822531a0fe88648fc09e9f")[..]);
        assert_eq!(
            secret.finished_key().0,
            unhex(
                "fcbe325d88fe0a23ac276c591cdbfe90895612d7c0cbcdb2\
                 1e3d1ffc20d96ed8148a1610d115f29b6771bccdf7a29fe2"
            )
        );
        assert_eq!(
            secret.next().0,
            unhex(
                "401331b63e9d59f202e8f041042d9516f4cd7fa2e2ee1463\
                 1d3b49fc340d7af37fc2c0c9f252d8036f81ec5b85cbe5db"
            )
        );
        assert_eq!(
            secret.finished_key().verify_data(&one),
            unhex(
                "ab9761ee4b5475590cc4dd8e348e18430f598a144e77c8f6\
                 efe72581d7c0fd9a1813200674ea74236455af9b72fd21d1"
            )
        );

        let ch1 = message_of(1, &[b'a'; 10]);
        let mut from_message = Transcript::after_retry_of(Sha384, &ch1).expect("one message");
        let mut from_hash = Transcript::after_retry(&sha384(&ch1));
        for transcript in [&mut from_message, &mut from_hash] {
            transcript.add(&message_of(2, &[b'b'; 20])).expect("one message");
            transcript.add(&message_of(1, &[b'c'; 30])).expect("one message");
            assert_eq!(
                transcript.hash(),
                unhex(
                    "9b4186a87aae2d970e6802ef5cfa2a0c0c66a9f1f02317df\
                     d4953b6c89144e2223c09ea0ab0faeb147b397e25fde1702"
                )
            );
        }
        let mut plain = Transcript::new(Sha384);
        assert_eq!(plain.hash(), sha384(b""));
        plain.add(&ch1).expect("one message");
        assert_eq!(plain.hash(), sha384(&ch1));
    }

    #[test]
    fn a_finished_message_is_checked_in_all_its_bytes_and_for_this_hash_only() {
        let key = TrafficSecret::from_bytes(counted::<32>(100)).finished_key();
        let hash = sha256(b"the handshake so far");
        let good = hmac_sha256(&key.0, &hash);
        assert!(key.verify(&hash, &good));
        for bit in 0..256 {
            let mut bad = good;
            bad[bit / 8] ^= 1 << (bit % 8);
            assert!(!key.verify(&hash, &bad), "bit {bit}");
        }
        assert!(!key.verify(&hash, &good[..31]));
        assert!(!key.verify(&hash, &[&good[..], &[0u8][..]].concat()));
        assert!(!key.verify(&hash, &[]));
        assert!(!key.verify(&sha256(b"another handshake"), &good));
        let other = TrafficSecret::from_bytes([7; 32]).finished_key();
        assert!(!other.verify(&hash, &good));

        let key = TrafficSecret::from_bytes([7; 48]).finished_key();
        let good = key.verify_data(&hash);
        assert!(key.verify(&hash, &good));
        for byte in 0..48 {
            let mut bad = good.to_vec();
            bad[byte] ^= 1;
            assert!(!key.verify(&hash, &bad), "byte {byte}");
        }
        assert!(!key.verify(&hash, &good[..32]));
        assert!(!key.verify(&hash, &good[..47]));
        assert!(!key.verify(&hash, &[&good[..], &[0u8][..]].concat()));
    }

    #[test]
    fn no_secret_shows_its_bytes() {
        let secret = TrafficSecret::from_bytes([0xAB; 32]);
        let (keys, finished) = (secret.keys(), secret.finished_key());
        let shown = format!("{secret:?} {keys:?} {finished:?} {:?}", EarlySecret::without_psk(Sha256));
        assert_eq!(shown, "TrafficSecret(..) Keys(..) FinishedKey(..) EarlySecret(..)");
    }

    #[test]
    fn every_label_and_context_is_within_what_hkdf_takes() {
        for label in [DERIVED, CLIENT_HANDSHAKE_TRAFFIC, SERVER_HANDSHAKE_TRAFFIC, CLIENT_APPLICATION_TRAFFIC,
                      SERVER_APPLICATION_TRAFFIC, FINISHED, KEY, IV, TRAFFIC_UPDATE] {
            assert!(label.len() <= hkdf::MAX_LABEL);
            // RFC 9846 section 7.1: a label of 12 bytes or fewer costs no extra hash round.
            assert!(label.len() <= 12, "{}", String::from_utf8_lossy(label));
        }
        assert_eq!((KEY_LEN, AES_128_KEY_LEN, IV_LEN), (32, 16, 12));
        assert_eq!(Sha256.output_len(), hkdf::HASH_LEN);
        assert_eq!((Sha384.output_len(), MAX_HASH_LEN), (hkdf_sha384::HASH_LEN, hkdf_sha384::HASH_LEN));
    }
}
