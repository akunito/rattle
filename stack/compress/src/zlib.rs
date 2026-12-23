//! The zlib format (RFC 1950): a two-byte header, a DEFLATE stream, then
//! the Adler-32 of the original bytes. PNG keeps its pixels and its ICC
//! profile in it (PNG section 10).

use crate::inflate::inflate_prefix;
use crate::{Error, deflate};

/// The method that the header names: DEFLATE with a window of up to 32 KiB.
const DEFLATE: u8 = 8;
/// The flag bit that says a preset dictionary follows the header.
const FDICT: u8 = 0x20;
/// Adler-32's modulus: the largest prime below 2^16.
const BASE: u32 = 65_521;
/// The most bytes that can be summed before the sums must be reduced, so
/// that they never pass 2^32 (RFC 1950 section 9, zlib's NMAX).
const RUN: usize = 5_552;

/// Adds `bytes` to an Adler-32 so far: `update(update(1, a), b) ==
/// adler32(a ++ b)`.
pub fn update(adler: u32, bytes: &[u8]) -> u32 {
    let (mut a, mut b) = (adler & 0xFFFF, adler >> 16);
    for run in bytes.chunks(RUN) {
        for &byte in run {
            a += byte as u32;
            b += a;
        }
        a %= BASE;
        b %= BASE;
    }
    (b << 16) | a
}

/// The Adler-32 of `bytes` (RFC 1950 section 8).
pub fn adler32(bytes: &[u8]) -> u32 {
    update(1, bytes)
}

/// `data` as a zlib stream: a 32 KiB window, no dictionary.
pub fn zlib(data: &[u8]) -> Vec<u8> {
    // 0x78 0x9C: method 8 with a 32 KiB window, the default level, and the
    // check bits that make the pair a multiple of 31.
    let mut out = vec![0x78, 0x9C];
    out.extend_from_slice(&deflate(data));
    out.extend_from_slice(&adler32(data).to_be_bytes());
    out
}

/// The bytes of a zlib stream, which must be all of `data`, refusing an
/// output longer than `max` bytes. A preset dictionary is a `Header` error:
/// nothing that reads these streams here has one to give.
pub fn unzlib(data: &[u8], max: usize) -> Result<Vec<u8>, Error> {
    let head = data.get(..2).ok_or(Error::Truncated)?;
    let (cmf, flg) = (head[0], head[1]);
    if cmf & 0x0F != DEFLATE || cmf >> 4 > 7 || (cmf as u16 * 256 + flg as u16) % 31 != 0 || flg & FDICT != 0 {
        return Err(Error::Header);
    }
    let (out, used) = inflate_prefix(&data[2..], max)?;
    let pos = 2 + used;
    let tail = data.get(pos..pos + 4).ok_or(Error::Truncated)?;
    if u32::from_be_bytes([tail[0], tail[1], tail[2], tail[3]]) != adler32(&out) {
        return Err(Error::Check);
    }
    if pos + 4 != data.len() {
        return Err(Error::Trailing);
    }
    Ok(out)
}
