//! Tests for `sfv`, most of them with the examples of RFC 9651 sections 3
//! and 4.

use crate::sfv::{
    get, parse_dictionary, parse_item, parse_list, serialize_dictionary, serialize_item, serialize_list, BareItem,
    Decimal, Error, InnerList, Item, Member, MAX_INPUT, MAX_MEMBERS, MAX_PARAMETERS,
};

fn bare(value: BareItem) -> Item {
    Item { value, parameters: Vec::new() }
}

fn token(text: &str) -> BareItem {
    BareItem::Token(text.to_string())
}

/// The item read from `text`, and `text` written again.
fn value_of(text: &str) -> BareItem {
    parse_item(text).unwrap().value
}

fn item_again(text: &str) -> String {
    serialize_item(&parse_item(text).unwrap()).unwrap()
}

fn list_again(text: &str) -> String {
    serialize_list(&parse_list(text).unwrap()).unwrap()
}

fn dictionary_again(text: &str) -> String {
    serialize_dictionary(&parse_dictionary(text).unwrap()).unwrap()
}

#[test]
fn each_bare_item_is_read_and_written() {
    for (text, value) in [
        ("42", BareItem::Integer(42)),
        ("-999999999999999", BareItem::Integer(-999_999_999_999_999)),
        ("4.5", BareItem::Decimal(Decimal::from_thousandths(4500).unwrap())),
        ("-0.001", BareItem::Decimal(Decimal::from_thousandths(-1).unwrap())),
        ("\"hello world\"", BareItem::String("hello world".to_string())),
        ("\"a\\\"b\\\\c\"", BareItem::String("a\"b\\c".to_string())),
        ("foo123/456", token("foo123/456")),
        (":cHJldGVuZCB0aGlzIGlzIGJpbmFyeSBjb250ZW50Lg==:", BareItem::Bytes(b"pretend this is binary content.".to_vec())),
        ("?1", BareItem::Boolean(true)),
        ("?0", BareItem::Boolean(false)),
        ("@1659578233", BareItem::Date(1_659_578_233)),
        (
            "%\"This is intended for display to %c3%bcsers.\"",
            BareItem::DisplayString("This is intended for display to \u{fc}sers.".to_string()),
        ),
    ] {
        assert_eq!(value_of(text), value, "{text}");
        assert_eq!(item_again(text), text);
    }
}

#[test]
fn a_whole_decimal_keeps_its_point() {
    assert_eq!(item_again("4.0"), "4.0");
    assert_eq!(item_again("1.50"), "1.5");
    assert_eq!(item_again("-0.0"), "0.0");
}

#[test]
fn bytes_are_read_without_their_padding() {
    assert_eq!(value_of(":YQ:"), BareItem::Bytes(b"a".to_vec()));
    assert_eq!(value_of("::"), BareItem::Bytes(Vec::new()));
    for n in 0..20u8 {
        let item = bare(BareItem::Bytes((0..n).map(|i| i.wrapping_mul(37)).collect()));
        assert_eq!(parse_item(&serialize_item(&item).unwrap()), Ok(item));
    }
}

#[test]
fn an_item_has_parameters_in_order_and_the_last_value_wins() {
    let item = parse_item("5; foo=bar;baz; foo=1").unwrap();
    assert_eq!(
        item.parameters,
        vec![("foo".to_string(), BareItem::Integer(1)), ("baz".to_string(), BareItem::Boolean(true))]
    );
    assert_eq!(serialize_item(&item).unwrap(), "5;foo=1;baz");
}

#[test]
fn a_list_holds_items_and_inner_lists() {
    assert_eq!(
        parse_list("sugar, tea, rum").unwrap(),
        ["sugar", "tea", "rum"].map(|t| Member::Item(bare(token(t)))).to_vec()
    );
    assert_eq!(list_again("sugar,\ttea ,rum  "), "sugar, tea, rum");
    let inner = "(\"foo\" \"bar\"), (\"baz\"), (\"bat\" \"one\"), ()";
    assert_eq!(list_again(inner), inner);
    assert_eq!(list_again("(\"foo\"; a=1;b=2);lvl=5, (  \"bar\"   \"baz\" );lvl=1"), "(\"foo\";a=1;b=2);lvl=5, (\"bar\" \"baz\");lvl=1");
    assert_eq!(parse_list("( )").unwrap(), vec![Member::InnerList(InnerList { items: vec![], parameters: vec![] })]);
    assert_eq!(parse_list(""), Ok(vec![]));
    assert_eq!(parse_list("   "), Ok(vec![]));
}

#[test]
fn a_dictionary_holds_members_by_key() {
    let dictionary = parse_dictionary("en=\"Applepie\", da=:w4ZibGV0w6ZydGU=:").unwrap();
    assert_eq!(
        get(&dictionary, "da"),
        Some(&Member::Item(bare(BareItem::Bytes("\u{c6}blet\u{e6}rte".as_bytes().to_vec()))))
    );
    assert_eq!(get(&dictionary, "fr"), None);
    // A true value is the key alone, with its parameters.
    assert_eq!(dictionary_again("a=?0, b, c; foo=bar"), "a=?0, b, c;foo=bar");
    assert_eq!(dictionary_again("c=?1;x=1"), "c;x=1");
    assert_eq!(dictionary_again("a=(1 2), b=3, a=4"), "a=4, b=3");
    assert_eq!(parse_dictionary(""), Ok(vec![]));
}

#[test]
fn what_the_algorithms_refuse_is_malformed() {
    for text in [
        "", " ", "\t1", "1\t", "1 2", "a b", "-", "- 1", "-.5", ".5", "1.", "1.2345", "1000000000000000",
        "1000000000000.0", "\"open", "\"\\x\"", "\"tab\there\"", "?2", "@1.5", "@", "%\"%C3%BC\"", "%\"%c3\"",
        "%\"%c\"", "%\"open", "*\"x", ":a-b:", ":YQ=:", ":a:", ":YQ", "(1)", "1;", "1;A", "1;a=", "1 ;a", "\u{e9}",
    ] {
        assert_eq!(parse_item(text), Err(Error::Malformed), "{text:?}");
    }
    for text in ["a,", "a, ", "a,,b", ",a", "\ta", "(a", "(a,b)", "(a\tb)", "((a))", "(a) ;x"] {
        assert_eq!(parse_list(text), Err(Error::Malformed), "{text:?}");
    }
    for text in ["a =1", "a= 1", "A=1", "a=1,", "1=a", "a;;b"] {
        assert_eq!(parse_dictionary(text), Err(Error::Malformed), "{text:?}");
    }
}

#[test]
fn a_value_the_syntax_cannot_hold_is_not_written() {
    for value in [
        BareItem::String("a\r\nSet-Cookie: x=1".to_string()),
        BareItem::String("\u{e9}".to_string()),
        token("a b"),
        token("1a"),
        token(""),
        BareItem::Integer(1_000_000_000_000_000),
        BareItem::Date(i64::MIN),
    ] {
        assert_eq!(serialize_item(&bare(value.clone())), Err(Error::Unwritable), "{value:?}");
    }
    for key in ["", "A", "1a", "a b", "a\n"] {
        let item = Item { value: BareItem::Integer(1), parameters: vec![(key.to_string(), BareItem::Integer(1))] };
        assert_eq!(serialize_item(&item), Err(Error::Unwritable), "{key:?}");
        let dictionary = vec![(key.to_string(), Member::Item(bare(BareItem::Integer(1))))];
        assert_eq!(serialize_dictionary(&dictionary), Err(Error::Unwritable), "{key:?}");
    }
    assert_eq!(Decimal::from_thousandths(1_000_000_000_000_000), None);
    // A display string holds any text, escaped.
    let item = bare(BareItem::DisplayString("100% \"sure\"\r\n".to_string()));
    let text = serialize_item(&item).unwrap();
    assert_eq!(text, "%\"100%25 %22sure%22%0d%0a\"");
    assert_eq!(parse_item(&text), Ok(item));
}

#[test]
fn the_limits_are_enforced() {
    let list = |n: usize| vec!["1"; n].join(",");
    assert_eq!(parse_list(&list(MAX_MEMBERS)).unwrap().len(), MAX_MEMBERS);
    assert_eq!(parse_list(&list(MAX_MEMBERS + 1)), Err(Error::TooLarge));
    let inner = |n: usize| format!("({})", vec!["1"; n].join(" "));
    assert!(parse_list(&inner(MAX_MEMBERS)).is_ok());
    assert_eq!(parse_list(&inner(MAX_MEMBERS + 1)), Err(Error::TooLarge));
    let keys = |n: usize, between: &str| (0..n).map(|i| format!("k{i}")).collect::<Vec<_>>().join(between);
    assert!(parse_dictionary(&keys(MAX_MEMBERS, ",")).is_ok());
    assert_eq!(parse_dictionary(&keys(MAX_MEMBERS + 1, ",")), Err(Error::TooLarge));
    assert!(parse_item(&format!("1;{}", keys(MAX_PARAMETERS, ";"))).is_ok());
    assert_eq!(parse_item(&format!("1;{}", keys(MAX_PARAMETERS + 1, ";"))), Err(Error::TooLarge));
    assert_eq!(parse_item(&"1".repeat(MAX_INPUT + 1)), Err(Error::TooLarge));
}

#[test]
fn the_limits_are_the_numbers_they_say() {
    let text = |n: usize| format!("\"{}\"", "x".repeat(n - 2));
    assert!(parse_item(&text(65_536)).is_ok());
    assert_eq!(parse_item(&text(65_537)), Err(Error::TooLarge));
    let list = |n: usize| vec!["1"; n].join(",");
    assert_eq!(parse_list(&list(1024)).map(|members| members.len()), Ok(1024));
    assert_eq!(parse_list(&list(1025)), Err(Error::TooLarge));
    let item = |n: usize| (0..n).fold("1".to_string(), |text, i| format!("{text};k{i}"));
    assert_eq!(parse_item(&item(256)).map(|item| item.parameters.len()), Ok(256));
    assert_eq!(parse_item(&item(257)), Err(Error::TooLarge));
}

#[test]
fn a_star_starts_a_key_and_a_token_and_a_key_may_hold_a_point() {
    assert_eq!(dictionary_again("*a.b=*c, d.e"), "*a.b=*c, d.e");
    assert_eq!(value_of("*"), token("*"));
}

#[test]
fn blanks_may_stand_around_the_items_of_an_inner_list_and_must_stand_between_them() {
    assert_eq!(list_again("(  1   \"a\"  ),  2"), "(1 \"a\"), 2");
    assert_eq!(list_again("1 , 2"), "1, 2");
    for text in ["(1\"a\")", "(\"a\"\"b\")", "(1?1)"] {
        assert_eq!(parse_list(text), Err(Error::Malformed), "{text:?}");
    }
}

#[test]
fn bytes_use_the_whole_alphabet_and_two_padding_signs_at_most() {
    assert_eq!(value_of(":+/+/:"), BareItem::Bytes(vec![0xfb, 0xff, 0xbf]));
    for text in [":====:", ":YQ======:"] {
        assert_eq!(parse_item(text), Err(Error::Malformed), "{text:?}");
    }
}

#[test]
fn spaces_around_a_value_are_no_part_of_it() {
    // RFC 9651 section 4.2: spaces before and after are dropped, a tab is not a space.
    assert_eq!(parse_item("  1  "), Ok(bare(BareItem::Integer(1))));
    assert_eq!(parse_list(" a ").map(|list| list.len()), Ok(1));
    assert_eq!(parse_item("1 \t"), Err(Error::Malformed));
    assert_eq!(parse_item("1 2"), Err(Error::Malformed));
}
