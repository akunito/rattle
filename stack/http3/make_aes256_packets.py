#!/usr/bin/env python3
# Copyright 2026 Open Rattle contributors
# SPDX-License-Identifier: Apache-2.0
"""Prints the packets with AES-256-GCM that `src/tests/protect.rs` seals and opens.

    make_aes256_packets.py

RFC 9001 has examples with AES-128-GCM and with ChaCha20-Poly1305, and none with AES-256-GCM. These are made by the
text of its section 5, with Python's `hmac` and with AES from the package `cryptography` (OpenSSL's), and share no
code with this crate. The same function first makes the server's Initial packet of appendix A.3 with AES-128-GCM, which
has to come out as the RFC has it. None of this is part of the normal test run.
"""
import hashlib
import hmac

from cryptography.hazmat.primitives.ciphers import Cipher, algorithms, modes
from cryptography.hazmat.primitives.ciphers.aead import AESGCM


def expand(hash_name, secret, label, length):
    label = b"tls13 " + label
    info = length.to_bytes(2, "big") + bytes([len(label)]) + label + b"\0"
    out, block, i = b"", b"", 1
    while len(out) < length:
        block = hmac.new(secret, block + info + bytes([i]), hash_name).digest()
        out, i = out + block, i + 1
    return out[:length]


class Keys:
    def __init__(self, hash_name, key_len, secret, of_header=None):
        self.hash_name, self.key_len, self.secret = hash_name, key_len, secret
        self.key = expand(hash_name, secret, b"quic key", key_len)
        self.iv = expand(hash_name, secret, b"quic iv", 12)
        self.hp = of_header or expand(hash_name, secret, b"quic hp", key_len)

    def next(self):
        secret = expand(self.hash_name, self.secret, b"quic ku", len(self.secret))
        return Keys(self.hash_name, self.key_len, secret, self.hp)

    def seal(self, header, number, number_len, payload):
        """`header` ends with the packet number."""
        nonce = (int.from_bytes(self.iv, "big") ^ number).to_bytes(12, "big")
        packet = bytearray(header + AESGCM(self.key).encrypt(nonce, payload, header))
        at = len(header) - number_len
        aes = Cipher(algorithms.AES(self.hp), modes.ECB()).encryptor()
        mask = aes.update(bytes(packet[at + 4 : at + 20]))
        packet[0] ^= mask[0] & (0x0F if packet[0] & 0x80 else 0x1F)
        for i in range(number_len):
            packet[at + i] ^= mask[1 + i]
        return bytes(packet)


def check():
    salt = bytes.fromhex("38762cf7f55934b34d179ae6a4c80cadccbb7f0a")
    initial = hmac.new(salt, bytes.fromhex("8394c8f03e515708"), hashlib.sha256).digest()
    keys = Keys("sha256", 16, expand("sha256", initial, b"server in", 32))
    header = bytes.fromhex("c1000000010008f067a5502a4262b50040750001")
    payload = bytes.fromhex(
        "02000000000600405a020000560303eefce7f7b37ba1d1632e96677825ddf73988cfc79825df566dc5430b9a045a1200130100002e"
        "00330024001d00209d3c940d89690b84d08a60993c144eca684d1081287c834d5311bcf32bb9da1a002b00020304"
    )
    packet = keys.seal(header, 1, 2, payload).hex()
    assert packet.startswith("cf000000010008f067a5502a4262b5004075c0d95a482cd0991cd25b0aac406a5816b6394100f37a1c69")
    assert packet.endswith("3d20398c276456cbc42158407dd074ee")


def main():
    check()
    keys = Keys("sha384", 32, bytes(range(48)))
    # The header of appendix A.5, and its payload: one PING frame.
    short = bytes([0x42]) + (654_360_564 & 0xFFFFFF).to_bytes(3, "big")
    print("1-RTT:", keys.seal(short, 654_360_564, 3, b"\x01").hex())
    length = (0x4000 | 1 + 40 + 16).to_bytes(2, "big")
    long = bytes([0xE0]) + bytes.fromhex("00000001") + b"\x02\xaa\xbb\x01\xcc" + length
    print("Handshake:", keys.seal(long + b"\x05", 5, 1, bytes([1] * 40)).hex())
    updated = bytes([0x46]) + (654_360_565 & 0xFFFFFF).to_bytes(3, "big")
    print("after an update:", keys.next().seal(updated, 654_360_565, 3, b"\x01").hex())


if __name__ == "__main__":
    main()
