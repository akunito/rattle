// Copyright 2026 Open Rattle contributors
// SPDX-License-Identifier: Apache-2.0

//! A slot without its data, as JSON: the head of a slot's file, and what the server answers.
//!
//! Reading is strict, since the text comes from a disk or a network: a name, an ID, a number or a list of versions
//! that this crate would not write is refused.

use crate::{check_device, check_slot, Id, Slot, Version};
use json::Value;

/// The largest whole number that JSON's numbers carry exactly.
const MAX_WHOLE: f64 = 9_007_199_254_740_991.0;

pub fn to_json(slot: &Slot) -> Value {
    let versions = slot.versions.iter().map(|version| {
        Value::Object(vec![
            ("id".into(), Value::String(version.id.to_string())),
            ("size".into(), Value::Number(version.size as f64)),
            ("saved_at".into(), Value::Number(version.saved_at as f64)),
            ("device".into(), Value::String(version.device.clone())),
        ])
    });
    let mut fields = vec![("name".into(), Value::String(slot.name.clone())), ("versions".into(), Value::Array(versions.collect()))];
    if slot.damaged {
        fields.push(("damaged".into(), Value::Bool(true)));
    }
    Value::Object(fields)
}

pub fn from_json(value: &Value) -> Option<Slot> {
    let name = value.get("name")?.as_str()?.to_string();
    check_slot(&name).ok()?;
    let Value::Array(items) = value.get("versions")? else { return None };
    let mut versions: Vec<Version> = Vec::new();
    for item in items {
        let version = Version {
            id: Id::parse(item.get("id")?.as_str()?)?,
            size: whole(item.get("size")?)?,
            saved_at: whole(item.get("saved_at")?)?,
            device: item.get("device")?.as_str()?.to_string(),
        };
        check_device(&version.device).ok()?;
        if versions.iter().any(|other| other.id == version.id) {
            return None;
        }
        versions.push(version);
    }
    let damaged = match value.get("damaged") {
        None => false,
        Some(Value::Bool(true)) if versions.is_empty() => true,
        Some(_) => return None,
    };
    Some(Slot { name, versions, damaged })
}

pub fn from_text(text: &[u8]) -> Option<Value> {
    json::decode(std::str::from_utf8(text).ok()?).ok()
}

fn whole(value: &Value) -> Option<u64> {
    let number = value.as_f64()?;
    ((0.0..=MAX_WHOLE).contains(&number) && number.fract() == 0.0).then_some(number as u64)
}
