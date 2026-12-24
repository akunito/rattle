// Copyright 2026 Open Rattle contributors
// SPDX-License-Identifier: Apache-2.0

//! Base64 (RFC 4648), the one reader and writer of this library: the standard alphabet with "=" at the end here, the
//! URL alphabet without it in [url].
//!
//! [decode] and [url::decode] accept exactly one text for each run of bytes, so two different texts never mean the same
//! key, signature or cookie. [decode_lenient] is the wider reading that structured header fields ask for.
//!
//! Keys go through here. The value of a digit is worked out by arithmetic: no branch and no table index in this source
//! depends on it, only on the length, the padding, and whether the text is valid. That is a property of the source;
//! nobody has read the machine code for it.

#![forbid(unsafe_code)]

#[cfg(test)]
mod tests;

/// The text is not the one spelling of any bytes. It says nothing about where, so it is safe to log beside a secret.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NotCanonical;

/// The digits for 62 and 63, the only two in which the alphabets differ.
const STANDARD: [u8; 2] = [b'+', b'/'];
const URL: [u8; 2] = [b'-', b'_'];

/// Writes bytes in the standard alphabet, filled up with "=" to a multiple of four.
pub fn encode(bytes: &[u8]) -> String {
    let mut out = write(bytes, STANDARD);
    while !out.len().is_multiple_of(4) {
        out.push('=');
    }
    out
}

/// Reads the standard alphabet strictly: full groups of four, "=" only where it belongs, unused bits zero.
pub fn decode(text: &str) -> Result<Vec<u8>, NotCanonical> {
    let (digits, padding) = split(text.as_bytes());
    if !text.len().is_multiple_of(4) || padding > 2 {
        return Err(NotCanonical);
    }
    read(digits, STANDARD)?.exact()
}

/// Reads the standard alphabet as RFC 9651, section 4.2.7, asks of a structured field: the "=" may be missing, and the
/// unused bits of the last digit may be set. For header fields only; never for a key, a signature or a token.
pub fn decode_lenient(text: &[u8]) -> Result<Vec<u8>, NotCanonical> {
    let (digits, padding) = split(text);
    if padding > 2 || (padding > 0 && !text.len().is_multiple_of(4)) {
        return Err(NotCanonical);
    }
    read(digits, STANDARD)?.known()
}

/// The alphabet for URLs, file names, cookies and tokens (RFC 4648, section 5), without "=" (RFC 7515, section 2).
pub mod url {
    pub use super::NotCanonical;

    /// How many characters [encode] writes for so many bytes.
    pub const fn encoded_len(bytes: usize) -> usize {
        let rest = bytes % 3;
        bytes / 3 * 4 + rest + (rest > 0) as usize
    }

    /// Writes bytes in the URL alphabet, without "=".
    pub fn encode(bytes: &[u8]) -> String {
        super::write(bytes, super::URL)
    }

    /// Reads the URL alphabet strictly: no "=", unused bits zero.
    pub fn decode(text: &str) -> Result<Vec<u8>, NotCanonical> {
        super::read(text.as_bytes(), super::URL)?.exact()
    }
}

/// The digits, and how many "=" stand after them.
fn split(text: &[u8]) -> (&[u8], usize) {
    let padding = text.iter().rev().take_while(|&&c| c == b'=').count();
    let (digits, _) = text.split_at(text.len() - padding);
    (digits, padding)
}

/// What the digits hold. "unknown" is not zero when one of them is no digit, "spare" when an unused bit is set.
struct Read {
    bytes: Vec<u8>,
    unknown: u32,
    spare: u32,
}

impl Read {
    fn known(self) -> Result<Vec<u8>, NotCanonical> {
        if self.unknown == 0 { Ok(self.bytes) } else { Err(NotCanonical) }
    }

    fn exact(self) -> Result<Vec<u8>, NotCanonical> {
        if self.spare == 0 { self.known() } else { Err(NotCanonical) }
    }
}

/// Reads digits without padding. Every digit is looked at, also after a wrong one.
fn read(digits: &[u8], last: [u8; 2]) -> Result<Read, NotCanonical> {
    if digits.len() % 4 == 1 {
        return Err(NotCanonical);
    }
    let mut out = Read { bytes: Vec::with_capacity(digits.len() / 4 * 3 + 2), unknown: 0, spare: 0 };
    for group in digits.chunks(4) {
        let mut bits = 0;
        for &digit in group {
            let value = value_of(digit, last);
            out.unknown |= value >> 6;
            bits = bits << 6 | value & 63;
        }
        bits <<= 6 * (4 - group.len());
        let whole = group.len() * 6 / 8;
        out.spare |= bits & (0x00ff_ffff >> (8 * whole));
        out.bytes.extend_from_slice(bits.to_be_bytes().get(1..1 + whole).ok_or(NotCanonical)?);
    }
    Ok(out)
}

/// Writes the digits without padding.
fn write(bytes: &[u8], last: [u8; 2]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for group in bytes.chunks(3) {
        let bits = group.iter().fold(0, |bits, &byte| bits << 8 | u32::from(byte)) << (8 * (3 - group.len()));
        for place in 0..=group.len() {
            out.push(digit_of(bits >> (18 - 6 * place) & 63, last));
        }
    }
    out
}

/// All ones when first <= value <= last, else zero. The numbers are below 2^31.
fn mask(value: u32, first: u32, last: u32) -> u32 {
    ((value.wrapping_sub(first) | last.wrapping_sub(value)) >> 31).wrapping_sub(1)
}

/// The value of a digit, or 64 for a character that is none.
fn value_of(digit: u8, last: [u8; 2]) -> u32 {
    let c = u32::from(digit);
    let [plus, slash] = last.map(u32::from);
    let found = mask(c, 65, 90) & (c.wrapping_sub(65) | 64)
        | mask(c, 97, 122) & (c.wrapping_sub(71) | 64)
        | mask(c, 48, 57) & (c.wrapping_add(4) | 64)
        | mask(c, plus, plus) & (62 | 64)
        | mask(c, slash, slash) & (63 | 64);
    found ^ 64
}

/// The digit for a value below 64.
fn digit_of(value: u32, last: [u8; 2]) -> char {
    let [plus, slash] = last.map(u32::from);
    let digit = mask(value, 0, 25) & value.wrapping_add(65)
        | mask(value, 26, 51) & value.wrapping_add(71)
        | mask(value, 52, 61) & value.wrapping_sub(4)
        | mask(value, 62, 62) & plus
        | mask(value, 63, 63) & slash;
    let [.., digit] = digit.to_be_bytes();
    char::from(digit)
}
