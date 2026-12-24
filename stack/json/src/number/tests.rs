//! A number keeps every digit it was given, and two compare as the numbers
//! they are.

use crate::{decode, encode, from_str, to_string, Form, Number, Value, EXACT};
use std::cmp::Ordering;

const TWO_53: u64 = EXACT + 1;

#[test]
fn an_integer_keeps_every_digit_through_text() {
    for n in [0, EXACT, TWO_53, TWO_53 + 1, i64::MAX as u64, i64::MAX as u64 + 1, u64::MAX] {
        assert_eq!(to_string(&n), n.to_string());
        assert_eq!(from_str::<u64>(&n.to_string()), Ok(n));
    }
    for n in [i64::MIN, i64::MIN + 1, -(TWO_53 as i64) - 1, -(TWO_53 as i64), -1, 0, TWO_53 as i64 + 1, i64::MAX] {
        assert_eq!(to_string(&n), n.to_string());
        assert_eq!(from_str::<i64>(&n.to_string()), Ok(n));
    }
    // One past either end is not the last one that fits.
    assert!(from_str::<u64>("18446744073709551616").is_err());
    assert!(from_str::<i64>("9223372036854775808").is_err());
    assert!(from_str::<i64>("-9223372036854775809").is_err());
}

#[test]
fn an_integer_has_one_form_whatever_its_type() {
    for zero in [Number::from(0u8), Number::from(0i32), Number::from(0i64), Number::from(0.0)] {
        assert!(matches!(zero.form(), Form::Positive(0)), "{zero:?}");
    }
    for one in [Number::from(-1i8), Number::from(-1i64), Number::from(-1.0)] {
        assert!(matches!(one.form(), Form::Negative(-1)), "{one:?}");
    }
    // -0 has a sign that no integer keeps.
    let Ok(Value::Number(zero)) = decode("-0") else { panic!() };
    assert!(matches!(zero.form(), Form::Float(n) if n == 0.0 && n.is_sign_negative()), "{zero:?}");
}

#[test]
fn a_float_that_may_have_been_rounded_is_no_integer() {
    for text in ["9007199254740993.0", "9.007199254740993e15", "1e19", "0.5", "1e300"] {
        assert!(from_str::<u64>(text).is_err(), "{text}");
    }
    assert!(from_str::<i64>("-9007199254740993.0").is_err());
    assert_eq!(Number::from(TWO_53 as f64).whole(), None);
    // Within EXACT nothing is rounded, so 3.0 and 3e0 are 3.
    assert_eq!((from_str("3.0"), from_str("3e0"), from_str("-0")), (Ok(3u8), Ok(3i64), Ok(0u8)));
    assert_eq!(from_str::<i64>("-9007199254740991.0"), Ok(-(EXACT as i64)));
    assert_eq!(from_str::<u64>("9007199254740991.0"), Ok(EXACT));
}

#[test]
fn the_digits_say_whether_a_text_is_whole() {
    // The nearest f64 of each is whole; the number is not.
    let rounded = ["4503599627370497.5", "9007199254740992.5", "-4503599627370497.5", "0.99999999999999999999", "0.99999999999999999999e5", "1.00000000000000000001", "10000000000000000000001e-22", "1e-400", "1e-99999999999999999999"];
    for text in rounded {
        assert!(from_str::<u64>(text).is_err() && from_str::<i64>(text).is_err(), "{text}");
        assert_eq!(from_str::<f64>(text), Ok(text.parse().unwrap()), "{text}");
    }
    for (text, n) in [("5.0", 5), ("1e3", 1000), ("1E+3", 1000), ("10e-1", 1), ("1.50e1", 15), ("1.5E1", 15), ("-120.0e-1", -12), ("0.000e-5", 0), ("-0e-9", 0), ("-0.0", 0), ("0e99999999999999999999", 0)] {
        assert_eq!(from_str::<i64>(text), Ok(n), "{text}");
    }
}

#[test]
fn a_float_is_read_back_as_the_same_float() {
    for n in [-0.0, 0.1, 1e-7, 5e-324, TWO_53 as f64, 1e16, 12_345_678_901_234_567_168.0, 1e300, f64::MIN] {
        let text = encode(&Value::Number(n.into()));
        let Ok(Value::Number(read)) = decode(&text) else { panic!("{text}") };
        assert!(matches!(read.form(), Form::Float(back) if back.to_bits() == n.to_bits()), "{text}: {read:?}");
    }
    assert_eq!(from_str::<f64>("9007199254740993"), Ok(TWO_53 as f64), "the nearest f64");
}

#[test]
fn numbers_compare_without_rounding() {
    let float = |n: f64| Number::from(n);
    // Each is less than the next, in either form.
    let rising = [
        float(f64::NEG_INFINITY),
        float(-1e300),
        Number::from(i64::MIN),
        Number::from(i64::MIN + 1),
        float(-1.5),
        Number::from(-1i64),
        float(-0.5),
        Number::from(0u8),
        float(0.5),
        Number::from(1u8),
        float(1.5),
        Number::from(TWO_53 - 1),
        float(TWO_53 as f64),
        Number::from(TWO_53 + 1),
        float(TWO_53 as f64 + 2.0),
        Number::from(u64::MAX),
        float(u64::MAX as f64),
        float(1e300),
        float(f64::INFINITY),
    ];
    for (i, a) in rising.iter().enumerate() {
        for (j, b) in rising.iter().enumerate() {
            assert_eq!(a.partial_cmp(b), Some(i.cmp(&j)), "{a} {b}");
            assert_eq!(a == b, i == j, "{a} {b}");
        }
    }
    for (whole, same) in [(Number::from(TWO_53), TWO_53 as f64), (Number::from(i64::MIN), i64::MIN as f64), (Number::from(0u8), -0.0)] {
        assert_eq!(whole.partial_cmp(&float(same)), Some(Ordering::Equal), "{whole}");
        assert_eq!(float(same), whole);
    }
    for n in [float(f64::NAN), Number::from(1u8), float(0.5)] {
        assert_eq!((n.partial_cmp(&float(f64::NAN)), float(f64::NAN).partial_cmp(&n)), (None, None));
    }
}
