#!/usr/bin/env python3
# Copyright 2026 Open Rattle contributors
# SPDX-License-Identifier: Apache-2.0
"""Prints the values of the key schedule with SHA-384 that `src/schedule.rs` is tested on.

    sha384_vectors.py

RFC 8448 has no trace with SHA-384. This is the schedule of RFC 9846, section 7, a second time, with nothing but
Python's `hmac` and `hashlib`. With SHA-256 the same lines have to give two values that `src/schedule.rs` has too.
The records with AES-256-GCM, for `src/record.rs`, take the cipher from the package `cryptography` (OpenSSL's).
"""
import hashlib
import hmac

from cryptography.hazmat.primitives.ciphers.aead import AESGCM


class Schedule:
    def __init__(self, name):
        self.name, self.length = name, hashlib.new(name).digest_size

    def hash(self, data):
        return hashlib.new(self.name, data).digest()

    def extract(self, salt, ikm):
        return hmac.new(salt, ikm, self.name).digest()

    def expand(self, secret, label, context=b"", length=None):
        length = self.length if length is None else length
        label = b"tls13 " + label
        info = length.to_bytes(2, "big") + bytes([len(label)]) + label + bytes([len(context)]) + context
        out, block, i = b"", b"", 1
        while len(out) < length:
            block = hmac.new(secret, block + info + bytes([i]), self.name).digest()
            out, i = out + block, i + 1
        return out[:length]

    def chain(self, shared, one, two):
        zeros, empty = bytes(self.length), self.hash(b"")
        early = self.extract(zeros, zeros)
        handshake = self.extract(self.expand(early, b"derived", empty), shared)
        main = self.extract(self.expand(handshake, b"derived", empty), zeros)
        return {
            "early": early,
            "handshake": handshake,
            "c hs traffic": self.expand(handshake, b"c hs traffic", self.hash(one)),
            "s hs traffic": self.expand(handshake, b"s hs traffic", self.hash(one)),
            "main": main,
            "c ap traffic": self.expand(main, b"c ap traffic", self.hash(two)),
            "s ap traffic": self.expand(main, b"s ap traffic", self.hash(two)),
        }


def message(kind, body):
    return bytes([kind]) + len(body).to_bytes(3, "big") + body


def retry(s):
    first = s.hash(message(1, b"a" * 10))
    return s.hash(message(254, first) + message(2, b"b" * 20) + message(1, b"c" * 30))


def record(s, secret, sequence, kind, content):
    """RFC 9846, section 5.2: the header is what the tag covers besides the content."""
    key, iv = s.expand(secret, b"key", length=32), s.expand(secret, b"iv", length=12)
    header = bytes([23, 3, 3]) + (len(content) + 1 + 16).to_bytes(2, "big")
    nonce = (int.from_bytes(iv, "big") ^ sequence).to_bytes(12, "big")
    return header + AESGCM(key).encrypt(nonce, content + bytes([kind]), header)


SHARED = bytes(range(100, 132))
ONE, TWO = b"hello transcript one", b"hello transcript two"


def main():
    known = Schedule("sha256")
    assert known.chain(SHARED, ONE, TWO)["main"].hex().startswith("fc6baf7fb2e361288f8ea67f")
    assert retry(known).hex().startswith("e9640e410b6611ef2ad67950")
    s = Schedule("sha384")
    for name, value in s.chain(SHARED, ONE, TWO).items():
        print(name + ":", value.hex())
    print("after a retry:", retry(s).hex())
    secret = bytes(range(48))
    print("key:", s.expand(secret, b"key", length=32).hex())
    print("iv:", s.expand(secret, b"iv", length=12).hex())
    print("finished:", s.expand(secret, b"finished").hex())
    print("traffic upd:", s.expand(secret, b"traffic upd").hex())
    print("quic key:", s.expand(secret, b"quic key", length=32).hex())
    print("quic iv:", s.expand(secret, b"quic iv", length=12).hex())
    print("quic hp:", s.expand(secret, b"quic hp", length=32).hex())
    print("quic ku:", s.expand(secret, b"quic ku").hex())
    for sequence, kind, content in [(0, 23, b"hello"), (1, 22, b"handshake")]:
        print("record %d:" % sequence, record(s, secret, sequence, kind, content).hex())
    print("verify_data:", s.extract(s.expand(secret, b"finished"), s.hash(ONE)).hex())


if __name__ == "__main__":
    main()
