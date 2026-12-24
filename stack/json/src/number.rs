//! What a JSON number is.
//!
//! Owns: `Number`, the only way to make one (the `From` impls and
//! `Number::read`), its two forms, its text, and how two numbers compare.
//! Never absorbs: the grammar of JSON text, which is `decode.rs`, and the
//! bytes of a binary format, which are the format's own.
//! An integer that fits `u64` or `i64` keeps every digit, through text and
//! through a binary format. Anything else is an `f64`. An `f64` beyond
//! `EXACT` may stand for a number that was rounded on its way into it, so it
//! never counts as an integer again.

use std::cmp::Ordering;
use std::fmt;

/// The largest whole number, 2^53 - 1, that an `f64` holds and that no other
/// whole number is rounded to: 2^53 + 1 becomes 2^53.
pub const EXACT: u64 = (1 << 53) - 1;

/// A JSON number. Two are equal when they are the same number, whatever their
/// form: the integer 2^53 is the float 2^53, and 2^53 + 1 is not.
#[derive(Clone, Copy, Debug)]
pub struct Number(Form);

/// The one form each number has, for a program that writes numbers itself.
#[derive(Clone, Copy, Debug)]
pub enum Form {
    Positive(u64),
    /// Below zero.
    Negative(i64),
    /// Not whole, -0.0, beyond `EXACT`, or rounded to a whole number from a
    /// text that was not one. One that is not finite has no JSON
    /// form, and every format writes `null` for it.
    Float(f64),
}

macro_rules! from_integer {
    ($($small:ty),* => $wide:ty) => {$(
        impl From<$small> for Number {
            fn from(n: $small) -> Number {
                Number::from(n as $wide)
            }
        }
    )*};
}
from_integer!(u8, u16, u32, usize => u64);
from_integer!(i8, i16, i32 => i64);

impl From<u64> for Number {
    fn from(n: u64) -> Number {
        Number(Form::Positive(n))
    }
}

impl From<i64> for Number {
    fn from(n: i64) -> Number {
        Number(if n < 0 { Form::Negative(n) } else { Form::Positive(n as u64) })
    }
}

impl From<f64> for Number {
    fn from(n: f64) -> Number {
        let minus_zero = n == 0.0 && n.is_sign_negative();
        if n.fract() == 0.0 && n.abs() <= EXACT as f64 && !minus_zero {
            Number::from(n as i64)
        } else {
            Number(Form::Float(n))
        }
    }
}

impl Number {
    /// Reads text that `decode` found to be a JSON number. `None` when it is
    /// too large for an `f64`.
    pub(crate) fn read(text: &str) -> Option<Number> {
        if let Ok(n) = text.parse::<u64>() {
            return Some(Number::from(n));
        }
        // "-0" is an integer to the parser, but it has a sign to keep.
        if let Ok(n @ ..0) = text.parse::<i64>() {
            return Some(Number::from(n));
        }
        let n = text.parse::<f64>().ok().filter(|n| n.is_finite())?;
        // 4503599627370497.5 has no f64 of its own and becomes a whole one.
        Some(if is_whole(text) { Number::from(n) } else { Number(Form::Float(n)) })
    }

    pub fn form(self) -> Form {
        self.0
    }

    /// The integer that this is, or `None` when it is not one or may have
    /// been rounded.
    pub fn whole(self) -> Option<i128> {
        match self.0 {
            Form::Positive(n) => Some(n.into()),
            Form::Negative(n) => Some(n.into()),
            Form::Float(n) => (n == 0.0 && n.is_sign_negative()).then_some(0),
        }
    }

    /// The nearest `f64`: a whole number beyond `EXACT` may be rounded.
    pub fn as_f64(self) -> f64 {
        match self.0 {
            Form::Positive(n) => n as f64,
            Form::Negative(n) => n as f64,
            Form::Float(n) => n,
        }
    }
}

/// Whether the JSON number `text` is a whole number, from its digits: 5.0,
/// 1e3 and 10e-1 are.
fn is_whole(text: &str) -> bool {
    let (digits, exponent) = text.split_once(['e', 'E']).unwrap_or((text, "0"));
    let (before, after) = digits.split_once('.').unwrap_or((digits, ""));
    let after = after.trim_end_matches('0');
    // The place of the last digit that is not 0, counted from the point.
    let last = if after.is_empty() {
        let kept = before.trim_end_matches('0');
        if kept.is_empty() {
            return true;
        }
        (before.len() - kept.len()) as i64
    } else {
        -(after.len() as i64)
    };
    // An exponent too long for i64 is below zero: above, no f64 holds the number.
    exponent.parse::<i64>().is_ok_and(|exponent| exponent.saturating_add(last) >= 0)
}

/// Compares without rounding `whole`. `None` when `float` is not a number.
fn compare(whole: i128, float: f64) -> Option<Ordering> {
    if float.is_nan() {
        return None;
    }
    // The cast cuts the fraction off, and holds an f64 too large for it at the
    // end of i128, which no Number reaches.
    let cut = float as i128;
    if whole != cut { Some(whole.cmp(&cut)) } else { 0.0.partial_cmp(&float.fract()) }
}

impl PartialOrd for Number {
    fn partial_cmp(&self, other: &Number) -> Option<Ordering> {
        match (self.whole(), other.whole()) {
            (Some(a), Some(b)) => Some(a.cmp(&b)),
            (Some(a), None) => compare(a, other.as_f64()),
            (None, Some(b)) => compare(b, self.as_f64()).map(Ordering::reverse),
            (None, None) => self.as_f64().partial_cmp(&other.as_f64()),
        }
    }
}

impl PartialEq for Number {
    fn eq(&self, other: &Number) -> bool {
        self.partial_cmp(other) == Some(Ordering::Equal)
    }
}

/// The JSON text of a finite number: an integer as its digits, and a float
/// always with a point or an exponent, so that it is read back as a float.
impl fmt::Display for Number {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            Form::Positive(n) => n.fmt(out),
            Form::Negative(n) => n.fmt(out),
            // Debug writes the shortest digits that read back to the same f64.
            Form::Float(n) => fmt::Debug::fmt(&n, out),
        }
    }
}

#[cfg(test)]
mod tests;
