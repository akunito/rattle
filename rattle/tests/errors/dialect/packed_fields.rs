// Copyright 2026 Open Rattle contributors
// SPDX-License-Identifier: Apache-2.0

#[derive(Clone, Copy)]
struct Point(u8, u64);

#[repr(C, packed)]
#[derive(Clone, Copy)]
struct Record {
    kind: u8,
    length: u32,
    point: Point,
}

fn borrow(it: &Record) -> &u32 {
    &it.length
}

fn borrow_mutably(it: &mut Record) {
    let _length = &mut it.length;
}

fn borrow_part(it: &Record) {
    let _first = &it.point.1;
}

fn call(it: Record) -> u32 {
    it.length.clone()
}

fn change_part(it: &mut Record) {
    it.point.1 = 5;
}

fn bind(it: Record) -> u32 {
    let Record { kind: _, length, point: _ } = it;
    length
}

fn assign(it: Record) -> u32 {
    let mut length = 0;
    Record { kind: _, length, point: _ } = it;
    length
}

/// These have no reference to an unaligned field.
fn fine(it: &mut Record) -> u32 {
    let Record { kind, length: _, .. } = *it;
    it.length += kind as u32;
    it.length = it.length - it.point.1 as u32;
    let _kind = &it.kind;
    let _address = &raw mut it.point.1;
    it.length
}
