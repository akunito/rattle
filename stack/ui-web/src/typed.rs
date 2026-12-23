//! The typed data of every standard event besides the four with a frame
//! kind of their own (`DELIVERED`). `ui.js` sends the event's numbers and
//! flags, then its texts, each in the order the event's fields are read
//! here: how many numbers and how many texts as two u32 words, the numbers
//! as f64, then each text as its length in a word and its UTF-8. All of it
//! is little-endian, so no digits are parsed.
//!
//! Owns: reading those into `ui_state::events::Event`. Never absorbs: the
//! frame around them (`lib.rs`), or picking them off a native event
//! (`ui.js`). A value the frame leaves out is 0 or "".

use ui_state::events::Event;
use ui_state::events::data::*;
use ui_state::files::FileInfo;
use ui_state::transfer::{Effect, Transfer};

/// The event at `at` in the kinds that are left, or how far past them.
fn pick<K: Copy>(all: &[K], at: &mut usize) -> Option<K> {
    let kind = all.get(*at).copied();
    if kind.is_none() {
        *at -= all.len();
    }
    kind
}

fn point(row: &[f64]) -> TouchPoint {
    TouchPoint { id: row[0] as i32, x: row[1], y: row[2], radius_x: row[3], radius_y: row[4], force: row[5] }
}

/// Files from three numbers (id, size, date) and two texts (name, type) each.
fn file_list(numbers: &[f64], texts: &[&str]) -> Vec<FileInfo> {
    let rows = numbers.chunks_exact(3).zip(texts.chunks_exact(2));
    rows.map(|(row, text)| FileInfo {
        id: row[0] as u64,
        name: text[0].to_owned(),
        size: row[1] as u64,
        mime: text[1].to_owned(),
        modified_ms: Some(row[2] as i64),
    })
    .collect()
}

/// Reads event `at` of `ui_state::events::names()` and hands it to
/// `then`. `None` if there is none, if it has a frame kind of its own, or
/// if the frame does not hold exactly what it says.
pub(crate) fn read<R>(mut at: usize, mut input: &[u8], then: impl FnOnce(Event<'_>) -> R) -> Option<R> {
    let (count, texts) = (crate::word(&mut input)? as usize, crate::word(&mut input)?);
    let (bytes, mut input) = input.split_at_checked(count.checked_mul(8)?)?;
    let numbers: Vec<f64> = bytes.as_chunks::<8>().0.iter().map(|bytes| f64::from_le_bytes(*bytes)).collect();
    let mut text = Vec::new();
    for _ in 0..texts {
        let length = crate::word(&mut input)? as usize;
        let (bytes, rest) = input.split_at_checked(length)?;
        text.push(std::str::from_utf8(bytes).ok()?);
        input = rest;
    }
    if !input.is_empty() {
        return None;
    }
    // The fields at fixed places, with zeros for what the frame leaves out.
    let (mut n, mut t) = ([0.0; 9], [""; 2]);
    n.iter_mut().zip(&numbers).for_each(|(field, sent)| *field = *sent);
    t.iter_mut().zip(&text).for_each(|(field, sent)| *field = *sent);
    // The numbers from `i` on: the rows of a list.
    let rows = |i: usize| numbers.get(i..).unwrap_or(&[]);
    // Every event with modifiers has them as its first number.
    let bits = n[0] as u8;
    let modifiers = Modifiers { shift: bits & 1 != 0, ctrl: bits & 2 != 0, alt: bits & 4 != 0, meta: bits & 8 != 0 };

    // What an event borrows lives here for the length of the call.
    let (touches, files, transfer);
    at = at.checked_sub(3)?; // click, input and submit
    let event = if let Some(kind) = pick(PointerKind::ALL, &mut at) {
        let device = match t[0] {
            "touch" => PointerType::Touch,
            "pen" => PointerType::Pen,
            _ => PointerType::Mouse,
        };
        Event::Pointer(kind, Pointer {
            id: n[1] as i32,
            kind: device,
            primary: n[2] != 0.0,
            x: n[3],
            y: n[4],
            buttons: n[5] as u16,
            pressure: n[6],
            width: n[7],
            height: n[8],
            modifiers,
        })
    } else if let Some(kind) = pick(MouseKind::ALL, &mut at) {
        Event::Mouse(kind, Mouse { x: n[1], y: n[2], button: n[3] as i16, buttons: n[4] as u16, modifiers })
    } else if let Some(kind) = pick(TouchKind::ALL, &mut at) {
        touches = rows(2).chunks_exact(6).map(point).collect::<Vec<_>>();
        let (touches, changed) = touches.split_at_checked(n[1] as usize)?;
        Event::Touch(kind, Touch { touches, changed, modifiers })
    } else if pick(&[()], &mut at).is_some() {
        let mode = match n[4] as u8 {
            1 => WheelMode::Line,
            2 => WheelMode::Page,
            _ => WheelMode::Pixel,
        };
        Event::Wheel(Wheel { dx: n[1], dy: n[2], dz: n[3], mode, x: n[5], y: n[6], modifiers })
    } else if let Some(kind) = pick(KeyKind::ALL, &mut at) {
        if kind == KeyKind::Down {
            return None;
        }
        Event::Key(kind, Key { key: t[0], code: t[1], repeat: n[1] != 0.0, composing: n[2] != 0.0, modifiers })
    } else if let Some(kind) = pick(FocusKind::ALL, &mut at) {
        Event::Focus(kind)
    } else if let Some(kind) = pick(ClipboardKind::ALL, &mut at) {
        Event::Clipboard(kind, Clipboard { text: text.first().copied() })
    } else if let Some(kind) = pick(DragKind::ALL, &mut at) {
        let effects = n[3] as u8;
        let allowed: Vec<_> = Effect::ALL.into_iter().filter(|effect| effects >> *effect as u8 & 1 != 0).collect();
        // The texts are the files' first, then each kind of data with its data.
        let dropped = file_list(rows(4), &text);
        let data = text.get(2 * dropped.len()..).unwrap_or(&[]).chunks_exact(2);
        let all = dropped.into_iter().fold(Transfer::new().allow(&allowed), Transfer::file);
        transfer = data.fold(all, |all, pair| all.with(pair[0], pair[1]));
        Event::Drag(kind, Drag { x: n[1], y: n[2], transfer: &transfer, modifiers })
    } else if let Some(kind) = pick(MediaKind::ALL, &mut at) {
        Event::Media(kind, Media {
            current_time: n[0],
            duration: n[1],
            volume: n[2],
            rate: n[3],
            muted: n[4] != 0.0,
            paused: n[5] != 0.0,
            ended: n[6] != 0.0,
        })
    } else if let Some(kind) = pick(AnimationKind::ALL, &mut at) {
        Event::Animation(kind, Animation { name: t[0], elapsed: n[0], pseudo: t[1] })
    } else if let Some(kind) = pick(TransitionKind::ALL, &mut at) {
        Event::Transition(kind, Transition { property: t[0], elapsed: n[0], pseudo: t[1] })
    } else if let Some(kind) = pick(ScrollKind::ALL, &mut at) {
        Event::Scroll(kind, ScrollPosition { top: n[0], left: n[1] })
    } else if let Some(kind) = pick(SelectionKind::ALL, &mut at) {
        Event::Selection(kind, Selection { start: n[0] as u32, end: n[1] as u32, text: t[0] })
    } else {
        let kind = pick(FormKind::ALL, &mut at)?;
        files = file_list(&numbers, text.get(1..).unwrap_or(&[]));
        Event::Form(kind, Form { value: t[0], files: &files })
    };
    Some(then(event))
}
