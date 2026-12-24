// Copyright 2026 Open Rattle contributors
// SPDX-License-Identifier: Apache-2.0

//! The library.

use crate::{mix, next};
use std::collections::{BTreeMap, HashMap};

pub fn sorting(seed: u64) -> u64 {
    let (mut state, mut sum) = (seed, 0);
    for count in [0, 1, 2, 20, 21, 100, 1000] {
        let mut pairs: Vec<(u32, usize)> = Vec::new();
        for at in 0..count {
            pairs.push((next(&mut state) as u32 % 50, at));
        }
        pairs.sort_by_key(|pair| pair.0);
        for pair in &pairs {
            mix(&mut sum, pair.0 as u64 * 1000 + pair.1 as u64);
        }
        pairs.sort_unstable();
        pairs.dedup_by_key(|pair| pair.0);
        mix(&mut sum, pairs.len() as u64);
    }
    sum
}

pub fn maps(seed: u64) -> u64 {
    let (mut state, mut sum) = (seed, 0);
    let mut table: HashMap<u64, u64> = HashMap::new();
    let mut tree: BTreeMap<u64, u64> = BTreeMap::new();
    for _ in 0..3000 {
        let number = next(&mut state);
        let key = number % 500;
        if number >> 60 < 6 {
            mix(&mut sum, table.remove(&key).unwrap_or(1));
            mix(&mut sum, tree.remove(&key).unwrap_or(1));
        } else {
            mix(&mut sum, table.insert(key, number).unwrap_or(2));
            mix(&mut sum, tree.insert(key, number).unwrap_or(2));
        }
    }
    for (key, value) in &tree {
        mix(&mut sum, key ^ value);
        mix(&mut sum, table[key]);
    }
    sum
}

pub fn text(seed: u64) -> u64 {
    let (mut state, mut sum) = (seed, 0);
    for _ in 0..100 {
        let number = next(&mut state);
        let text = format!(
            "{number} {:x} {:>8} {:?} {:.3} {}",
            number as u32,
            number as i16,
            Some("a\n\u{e9}"),
            (number >> 40) as f64 / 64.0,
            (number >> 50) as f32,
        );
        for byte in text.bytes() {
            mix(&mut sum, byte as u64);
        }
        for word in text.split(' ') {
            mix(&mut sum, word.parse::<u64>().unwrap_or(9));
            mix(&mut sum, word.parse::<f64>().map_or(8, |it| it.to_bits()));
        }
        mix(&mut sum, text.to_uppercase().chars().count() as u64);
    }
    sum
}
