#!/usr/bin/env python3
# Copyright 2026 Open Rattle contributors
# SPDX-License-Identifier: Apache-2.0
"""Prints the known answers of `src/hkdf_sha384.rs`: HKDF with SHA-384 and HKDF-Expand-Label.

    make_hkdf_sha384_vectors.py

Each value is made twice, by the formulas of RFC 5869 over Python's `hmac`, and by HKDF and HKDFExpand of the
package `cryptography` (OpenSSL's), and the two have to agree. None of this is part of the normal test run.
"""
import hashlib, hmac
from cryptography.hazmat.primitives import hashes, hmac as other_hmac
from cryptography.hazmat.primitives.kdf.hkdf import HKDFExpand


def mac(key, data):
    return hmac.new(key, data, hashlib.sha384).digest()


def extract(salt, ikm):
    other = other_hmac.HMAC(salt or bytes(48), hashes.SHA384())
    other.update(ikm)
    prk = mac(salt or bytes(48), ikm)
    assert prk == other.finalize()
    return prk


def expand(prk, info, length):
    out, block = b"", b""
    for i in range(1, -(-length // 48) + 1):
        block = mac(prk, block + info + bytes([i]))
        out += block
    out = out[:length]
    assert out == HKDFExpand(hashes.SHA384(), length, info).derive(prk)
    return out


def label(secret, name, context, length):
    name = b"tls13 " + name
    info = length.to_bytes(2, "big") + bytes([len(name)]) + name + bytes([len(context)]) + context
    return expand(secret, info, length)


secret = bytes(range(48))
print("extract, salt 00..0c, 22 bytes 0b:", extract(bytes(range(13)), b"\x0b" * 22).hex())
print("extract, salt of 200 bytes:", extract(bytes(range(200)), b"\x0b" * 22).hex())
print("extract, no salt, 48 zeros:", extract(b"", bytes(48)).hex())
print("expand, info f0..f9, 150 bytes:", expand(secret, bytes(range(0xF0, 0xFA)), 150).hex())
print("SHA-384 of the longest output:", hashlib.sha384(expand(secret, b"info", 255 * 48)).hexdigest())
print("label derived, hash of nothing, 48:", label(secret, b"derived", hashlib.sha384().digest(), 48).hex())
print("label key, 32:", label(secret, b"key", b"", 32).hex())
print("label iv, 12:", label(secret, b"iv", b"", 12).hex())
print("SHA-384 of label x, context of 255, 300:", hashlib.sha384(label(secret, b"x", bytes(range(255)), 300)).hexdigest())
