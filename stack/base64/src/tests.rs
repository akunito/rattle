// Copyright 2026 Open Rattle contributors
// SPDX-License-Identifier: Apache-2.0

use crate::{NotCanonical, decode, decode_lenient, encode, url};

/// RFC 4648, section 10.
const VECTORS: [(&str, &str); 7] = [
    ("", ""),
    ("f", "Zg=="),
    ("fo", "Zm8="),
    ("foo", "Zm9v"),
    ("foob", "Zm9vYg=="),
    ("fooba", "Zm9vYmE="),
    ("foobar", "Zm9vYmFy"),
];

/// Every byte value, in runs of every length up to 300.
fn runs() -> impl Iterator<Item = Vec<u8>> {
    (0..=300u32).map(|len| (0..len).map(|i| ((i * 7 + len) % 256) as u8).collect())
}

#[test]
fn the_examples_of_the_rfc() {
    for (bytes, text) in VECTORS {
        assert_eq!(encode(bytes.as_bytes()), text);
        assert_eq!(decode(text), Ok(bytes.into()), "{text}");
        let bare = text.trim_end_matches('=');
        assert_eq!(url::encode(bytes.as_bytes()), bare);
        assert_eq!(url::decode(bare), Ok(bytes.into()), "{bare}");
    }
}

#[test]
fn the_last_two_digits_tell_the_alphabets_apart() {
    assert_eq!(encode(&[0xfb, 0xfd, 0x3d]), "+/09");
    assert_eq!(decode("+/09"), Ok(vec![0xfb, 0xfd, 0x3d]));
    assert_eq!(url::encode(&[0xfb, 0xfd, 0x3d]), "-_09");
    assert_eq!(url::decode("-_09"), Ok(vec![0xfb, 0xfd, 0x3d]));
    assert_eq!(url::decode("-_8"), Ok(vec![0xfb, 0xff]));
    for text in ["-_09", "+_09", "-/09"] {
        assert_eq!(decode(text), Err(NotCanonical), "{text}");
        assert_eq!(decode_lenient(text.as_bytes()), Err(NotCanonical), "{text}");
    }
    for text in ["+/09", "+_09", "-/09"] {
        assert_eq!(url::decode(text), Err(NotCanonical), "{text}");
    }
}

#[test]
fn what_is_written_is_read_back_for_every_length() {
    for bytes in runs() {
        let text = encode(&bytes);
        assert_eq!(text.len(), bytes.len().div_ceil(3) * 4);
        assert_eq!(decode(&text).as_ref(), Ok(&bytes));
        assert_eq!(decode_lenient(text.as_bytes()).as_ref(), Ok(&bytes));
        let text = url::encode(&bytes);
        assert_eq!(text.len(), url::encoded_len(bytes.len()));
        assert_eq!(url::decode(&text).as_ref(), Ok(&bytes));
    }
}

/// Counts instead of examples: of all texts of two (three) digits, exactly as many are read as there are one (two)
/// byte values, so no run of bytes has a second spelling.
#[test]
fn every_run_of_bytes_has_exactly_one_spelling() {
    let characters = || (0..=127u8).map(char::from);
    let (mut one, mut two) = (0, 0);
    for a in characters() {
        for b in characters() {
            let text = String::from_iter([a, b]);
            one += u32::from(url::decode(&text).is_ok());
            assert_eq!(decode(&(text.clone() + "==")).is_ok(), standard(&text) && last_bits(b, 4), "{text:?}");
            if text.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_') {
                for c in characters() {
                    let text = String::from_iter([a, b, c]);
                    two += u32::from(url::decode(&text).is_ok());
                }
            }
        }
    }
    assert_eq!((one, two), (256, 65536));
}

fn standard(text: &str) -> bool {
    text.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'+' || c == b'/')
}

/// Whether the last bits of a digit of the standard alphabet are zero.
fn last_bits(digit: char, bits: u32) -> bool {
    const DIGITS: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    DIGITS.find(digit).is_some_and(|value| value.trailing_zeros() >= bits)
}

#[test]
fn the_strict_reading_refuses_every_other_spelling() {
    let bad = [
        "Z", "Zg", "Zg=", "Zm9", "Zm9vY", "Zm9vYmF", "=", "==", "===", "====", "Z===", "Zg===", "=Zg=", "Z=g=", "AA=A",
        "Zg==Zg==", "Zm9v====", "Zh==", "Zm9=", "Z g=", "Zm 9", " Zm9v", "Zm9v ", "Zm9v\n", "Zm9v\r\n", "Zm9v\tYmFy", "Zm9v!", "Zm9*",
        "Zm-v", "Zm_v", "Zm9\0", "Zm\u{e9}=", "\u{e9}\u{e9}", "AAAAAAAAAAAAAAAAAAAAAB==",
    ];
    for text in bad {
        assert_eq!(decode(text), Err(NotCanonical), "{text:?}");
    }
    let bad = [
        "A", "Z", "Zg==", "Zg=", "Zm9vY", "Zh", "Zm9", "-_9", "Zm9vYh", "Zm9v ", " Zm9v", "Zm9v\n", "Zm+v", "Zm/v", "Zm+/",
        "Zm-_\u{e9}", "Zm9v!", "Zm9\0",
    ];
    for text in bad {
        assert_eq!(url::decode(text), Err(NotCanonical), "{text:?}");
    }
}

/// RFC 6455 prints a key whose unused bits are set (erratum 3150).
#[test]
fn a_key_with_unused_bits_set_is_refused() {
    assert_eq!(decode("AQIDBAUGBwgJCgsMDQ4PEC=="), Err(NotCanonical));
    assert_eq!(decode("AQIDBAUGBwgJCgsMDQ4PEA=="), Ok((1..=16).collect()));
}

#[test]
fn the_lenient_reading_allows_missing_padding_and_unused_bits_only() {
    for text in ["Zg==", "Zg", "Zh==", "Zh"] {
        assert_eq!(decode_lenient(text.as_bytes()), Ok(b"f".into()), "{text}");
    }
    for text in ["Zm8=", "Zm8", "Zm9"] {
        assert_eq!(decode_lenient(text.as_bytes()), Ok(b"fo".into()), "{text}");
    }
    assert_eq!(decode_lenient(b""), Ok(Vec::new()));
    for text in ["A", "Z", "Zg=", "Zm9v=", "Zm9vY", "Z===", "====", "Zm9v====", "=Zg=", "Zm-v", "Zm9v\n", "Zm 9", "Zm9*"] {
        assert_eq!(decode_lenient(text.as_bytes()), Err(NotCanonical), "{text:?}");
    }
}

#[test]
fn the_source_has_no_place_that_can_panic() {
    let found = no_panic::sites(include_str!("lib.rs"));
    assert!(found.is_empty(), "{found:?}");
}
