// Copyright 2026 Open Rattle contributors
// SPDX-License-Identifier: Apache-2.0

//! HKDF with HMAC-SHA-384 (RFC 5869), and `HKDF-Expand-Label` of TLS 1.3 (RFC 9846, section 7.1), for the key
//! schedule of `TLS_AES_256_GCM_SHA384`.
//!
//! What [`hkdf`](crate::hkdf) says about its functions holds here with 48 in place of 32: a `prk` and a `secret` are
//! at least 48 bytes, `extract` gives 48, and `expand` at most 255 blocks of 48 (12,240 bytes). The errors, and the
//! limits of a label and of a context, are those of `hkdf`, and `out` is not touched when an error is returned.
//!
//! It is a module of its own, since the text of `hkdf` is the one that is proved.
//!
//! Status: plain Rust, tested against two other implementations (`make_hkdf_sha384_vectors.py`). **Not proved.** No
//! published vectors of HKDF with SHA-384 are known to the authors: RFC 5869 has SHA-256 and SHA-1 only. Nothing
//! checks by machine that the running time is independent of the secrets, and they are not wiped from memory.

use crate::hkdf::{Error, MAX_CONTEXT, MAX_LABEL};
use crate::hmac::HmacSha384;

/// The length of the hash, and so of `extract`'s output and of a block of `expand`.
pub const HASH_LEN: usize = 48;

/// The most bytes `expand` can make: 255 blocks (RFC 5869, section 2.3).
pub const MAX_OUTPUT: usize = 255 * HASH_LEN;

const LABEL_PREFIX: &[u8] = b"tls13 ";

/// HKDF-Extract (RFC 5869, section 2.2): `HMAC(salt, ikm)`. An empty `salt` is the same as 48 zero bytes.
pub fn extract(salt: &[u8], ikm: &[u8]) -> [u8; HASH_LEN] {
    let mut mac = HmacSha384::new(salt);
    mac.update(ikm);
    mac.finish()
}

/// HKDF-Expand (RFC 5869, section 2.3): fills `out` from `prk` and `info`.
pub fn expand(prk: &[u8], info: &[u8], out: &mut [u8]) -> Result<(), Error> {
    if prk.len() < HASH_LEN {
        return Err(Error::KeyTooShort);
    }
    if out.len() > MAX_OUTPUT {
        return Err(Error::OutputTooLong);
    }
    let base = HmacSha384::new(prk);
    let mut previous: Option<[u8; HASH_LEN]> = None;
    // (at most 255 blocks, checked above)
    for (chunk, counter) in out.chunks_mut(HASH_LEN).zip(1..=255u8) {
        let mut mac = base.clone();
        if let Some(previous) = &previous {
            mac.update(previous);
        }
        mac.update(info);
        mac.update(&[counter]);
        let block = mac.finish();
        chunk.copy_from_slice(&block[..chunk.len()]);
        previous = Some(block);
    }
    Ok(())
}

/// HKDF-Expand-Label (RFC 9846, section 7.1): fills `out` from `secret`, `label` (without the `tls13 ` prefix, 1 to
/// 249 bytes) and `context` (0 to 255 bytes).
pub fn expand_label(secret: &[u8], label: &[u8], context: &[u8], out: &mut [u8]) -> Result<(), Error> {
    if label.is_empty() || label.len() > MAX_LABEL {
        return Err(Error::LabelLength);
    }
    if context.len() > MAX_CONTEXT {
        return Err(Error::ContextTooLong);
    }
    // (`MAX_OUTPUT` is under 2^16)
    let length = u16::try_from(out.len()).map_err(|_| Error::OutputTooLong)?;
    let mut info = length.to_be_bytes().to_vec();
    info.push((LABEL_PREFIX.len() + label.len()) as u8);
    info.extend_from_slice(LABEL_PREFIX);
    info.extend_from_slice(label);
    info.push(context.len() as u8);
    info.extend_from_slice(context);
    expand(secret, &info, out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sha2::sha384;

    fn hex(b: &[u8]) -> String {
        b.iter().map(|x| format!("{x:02x}")).collect()
    }

    fn counted(len: usize) -> Vec<u8> {
        (0..len).map(|i| i as u8).collect()
    }

    fn expanded(prk: &[u8], info: &[u8], len: usize) -> Vec<u8> {
        let mut out = vec![0; len];
        expand(prk, info, &mut out).unwrap();
        out
    }

    fn label_out(secret: &[u8], label: &[u8], context: &[u8], len: usize) -> Vec<u8> {
        let mut out = vec![0; len];
        expand_label(secret, label, context, &mut out).unwrap();
        out
    }

    /// The values are those that `make_hkdf_sha384_vectors.py` prints, line by line.
    #[test]
    fn hkdf_sha384_known_answers() {
        assert_eq!(
            hex(&extract(&counted(13), &[0x0b; 22])),
            "704b39990779ce1dc548052c7dc39f303570dd13fb39f7acc564680bef80e8dec70ee9a7e1f3e293ef68eceb072a5ade"
        );
        assert_eq!(
            hex(&extract(&counted(200), &[0x0b; 22])),
            "f15ad3a5e452d69811a32bbc69f44f9bb24611f03a660890637d93f9eaf7dee4fd27bc98b8ef9cff18fc81ae6b73f87f"
        );
        assert_eq!(
            hex(&extract(b"", &[0; 48])),
            "7ee8206f5570023e6dc7519eb1073bc4e791ad37b5c382aa10ba18e2357e716971f9362f2c2fe2a76bfd78dfec4ea9b5"
        );
        let secret = counted(48);
        let long = expanded(&secret, &[0xf0, 0xf1, 0xf2, 0xf3, 0xf4, 0xf5, 0xf6, 0xf7, 0xf8, 0xf9], 150);
        assert_eq!(
            hex(&long),
            "a653565e368b29123cb52efacc62c752b137e866abd4dc38c283094178fdc8b25a2b174649bd763d6fc5c4ab2b2cd3e8\
             38a346b04b62483752539ef286eeff7585a1b367e7dbb0cc1fd87e9150f077706238d8b909101bfde0fb5d40a0c18587\
             064b3f936ac094517d50b05cab60192ff224b16d3dd5b45ae9bba013a7ad94aa5add582718c55c7ef036d4088e779123\
             a3ac08e1c5f3"
        );
        for len in [0, 1, 47, 48, 49, 96, 97] {
            let info = [0xf0, 0xf1, 0xf2, 0xf3, 0xf4, 0xf5, 0xf6, 0xf7, 0xf8, 0xf9];
            assert_eq!(expanded(&secret, &info, len), long[..len], "length {len}");
        }
        assert_eq!(
            hex(&sha384(&expanded(&secret, b"info", MAX_OUTPUT))),
            "409120f1dda247e1898b7a06d449031073865b84dafbf5770dd0833ca5b183ebb36dd3eabd5ff56422260c925ffb2cd1"
        );
        assert_eq!(
            hex(&label_out(&secret, b"derived", &sha384(b""), 48)),
            "85672c80162b3076b4a14618cbbf66e53d55d61cdb683aba9f7c48d5b65a6a3b1c9d6c2638eed961d9f80878eca9fb56"
        );
        assert_eq!(
            hex(&label_out(&secret, b"key", b"", 32)),
            "6877d022f1c61d24ebb7487c16752d9a4798e40431c75b39320e537c90e23225"
        );
        assert_eq!(
            hex(&label_out(&secret, b"iv", b"", 12)),
            "42822531a0fe88648fc09e9f"
        );
        assert_eq!(
            hex(&sha384(&label_out(&secret, b"x", &counted(255), 300))),
            "c9b01c6926184ab28709753d65417d79c6318d1a350196fd6f0f96d8d62ccf0b9f104021c3d0f1d900867faf1dffce3b"
        );
    }

    #[test]
    fn hkdf_sha384_refuses_what_it_cannot_make() {
        let secret = [7; 48];
        let mut out = [0xee; 8];
        for len in [0, 32, 47] {
            assert_eq!(expand(&secret[..len], b"", &mut out), Err(Error::KeyTooShort), "key of {len}");
            assert_eq!(expand_label(&secret[..len], b"key", b"", &mut out), Err(Error::KeyTooShort));
        }
        for len in [0, 250, 1000] {
            let refused = expand_label(&secret, &vec![b'a'; len], b"", &mut out);
            assert_eq!(refused, Err(Error::LabelLength), "label of {len}");
        }
        assert_eq!(expand_label(&secret, b"key", &[0; 256], &mut out), Err(Error::ContextTooLong));
        assert_eq!(out, [0xee; 8], "nothing is written on an error");
        assert_eq!(expand_label(&secret, &[b'a'; 249], &[0; 255], &mut out), Ok(()));
        assert_eq!(expand_label(&secret, b"a", b"", &mut out), Ok(()));
        for len in [MAX_OUTPUT + 1, MAX_OUTPUT + 48, 1 << 16, (1 << 16) + 32] {
            let mut out = vec![0xee; len];
            assert_eq!(expand(&secret, b"info", &mut out), Err(Error::OutputTooLong), "length {len}");
            assert_eq!(expand_label(&secret, b"key", b"", &mut out), Err(Error::OutputTooLong), "length {len}");
            assert!(out.iter().all(|&b| b == 0xee), "length {len} was written");
        }
    }
}
