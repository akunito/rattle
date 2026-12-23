// Copyright 2026 Open Rattle contributors
// SPDX-License-Identifier: Apache-2.0

/// A drop would need a reference to the box, which isn't aligned.
#[repr(packed)]
struct Owner {
    kind: u8,
    value: Box<u32>,
}

/// Nothing has to move here.
#[repr(packed)]
struct Fine(u8, NotCopy);

struct NotCopy(u8);
