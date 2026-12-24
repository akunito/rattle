# Copyright 2026 Zdgsd
# SPDX-License-Identifier: Apache-2.0
"""Changing and shrinking the input of a fuzz target.

Owns: the mutators, which draw only from the `rng` they are given, and the shrinker.
Never: a file, a clock, or a program.
"""

_FUZZ_TMIN_RUNS = 255  # cargo fuzz tmin's default number of attempts
_FUZZ_MOST_STEPS = 4  # the most mutations stacked on one input
_FUZZ_INTERESTING = (0, 1, 2, 3, 4, 7, 8, 9, 10, 15, 16, 31, 32, 33, 63, 64, 65, 100, 127, 128,
                     129, 255, 256, 257, 511, 512, 1000, 1023, 1024, 4095, 4096, 10000, 32767,
                     32768, 65535, 65536, 100000, 2**31 - 1, 2**31, 2**32 - 1, 2**32,
                     2**63 - 1, 2**63, 2**64 - 1)


# The mutators: each takes bytes and returns bytes, and draws only from `rng`
# (a random.Random), so that one seed gives one sequence.

def mut_flip_bit(data, rng, max_len, corpus):
    if not data:
        return data
    out = bytearray(data)
    out[rng.randrange(len(out))] ^= 1 << rng.randrange(8)
    return bytes(out)


def mut_change_byte(data, rng, max_len, corpus):
    if not data:
        return data
    out = bytearray(data)
    at = rng.randrange(len(out))
    out[at] = (out[at] + 1 + rng.randrange(255)) % 256  # never the same byte
    return bytes(out)


def mut_insert_bytes(data, rng, max_len, corpus):
    room = max_len - len(data)
    if room <= 0:
        return data
    count = 1 + rng.randrange(min(room, 16))
    at = rng.randrange(len(data) + 1)
    return data[:at] + bytes(rng.randrange(256) for _ in range(count)) + data[at:]


def mut_delete_bytes(data, rng, max_len, corpus):
    if not data:
        return data
    at = rng.randrange(len(data))
    count = 1 + rng.randrange(min(len(data) - at, 16))
    return data[:at] + data[at + count:]


def mut_copy_inside(data, rng, max_len, corpus):
    """Copy a piece of the input to another place in it (inserting or overwriting)."""
    if not data:
        return data
    start = rng.randrange(len(data))
    piece = data[start:start + 1 + rng.randrange(min(len(data) - start, 32))]
    at = rng.randrange(len(data) + 1)
    if rng.randrange(2) and len(data) + len(piece) <= max_len:
        return data[:at] + piece + data[at:]
    return (data[:at] + piece + data[at + len(piece):])[:max_len]


def mut_splice(data, rng, max_len, corpus):
    """The start of this input and the end of another one of the corpus."""
    if not corpus:
        return data
    other = corpus[rng.randrange(len(corpus))]
    cut = rng.randrange(len(data) + 1)
    return (data[:cut] + other[rng.randrange(len(other) + 1):])[:max_len]


def mut_interesting_integer(data, rng, max_len, corpus):
    """Write a number from `_FUZZ_INTERESTING`, as 1, 2, 4 or 8 bytes in either byte order,
    over the input (or at its end, growing it)."""
    size = (1, 2, 4, 8)[rng.randrange(4)]
    value = _FUZZ_INTERESTING[rng.randrange(len(_FUZZ_INTERESTING))] % (1 << (8 * size))
    piece = value.to_bytes(size, "little" if rng.randrange(2) else "big")
    at = rng.randrange(len(data) + 1)
    return (data[:at] + piece + data[at + size:])[:max_len]


FUZZ_MUTATORS = (mut_flip_bit, mut_change_byte, mut_insert_bytes, mut_delete_bytes,
                 mut_copy_inside, mut_splice, mut_interesting_integer)


def fuzz_mutate(data, corpus, rng, max_len):
    """A new input: one to `_FUZZ_MOST_STEPS` mutators in a row. It always differs from `data`
    unless nothing can change it (max_len 0)."""
    for _ in range(8):
        out = data
        for _ in range(1 + rng.randrange(_FUZZ_MOST_STEPS)):
            out = FUZZ_MUTATORS[rng.randrange(len(FUZZ_MUTATORS))](out, rng, max_len, corpus)
        if out != data:
            return out[:max_len]
    if len(data) < max_len:
        return data + bytes([rng.randrange(256)])
    return mut_change_byte(data, rng, max_len, corpus)


def fuzz_shrink(data, crashes, attempts=_FUZZ_TMIN_RUNS):
    """A smaller input than `data` for which `crashes(input)` is still true: first whole pieces
    are cut out (halves, then quarters, and so on down to single bytes), then each byte that is
    left is made 0 where it can be. Not more than `attempts` calls of `crashes`. The result is
    never longer than `data`, and `data` itself if nothing works."""
    best, left = bytes(data), [attempts]

    def tries(candidate):
        if left[0] <= 0:
            return False
        left[0] -= 1
        return crashes(candidate)

    size = max(1, len(best) // 2)
    while best and left[0] > 0:
        at, shrunk = 0, False
        while at < len(best) and left[0] > 0:
            if tries(best[:at] + best[at + size:]):
                best, shrunk = best[:at] + best[at + size:], True
            else:
                at += size
        if size > 1:
            size //= 2
        elif not shrunk:
            break
    for at in range(len(best)):
        if best[at] != 0:
            candidate = best[:at] + b"\0" + best[at + 1:]
            if tries(candidate):
                best = candidate
    return best
