//! Styles: class lists, inline values, scoped sheets and the head entry.

use crate::element::{Element, Node};
use crate::render::render_to_string;
use crate::style::{classes, inline, scope, Sheet, StyleError};

#[test]
fn classes_keep_each_true_name_once_in_order() {
    assert_eq!(classes(&[("btn", true), ("off", false), ("big", true), ("btn", true)]), Ok("btn big".to_string()));
    assert_eq!(classes(&[("a", false)]), Ok(String::new()));
    assert_eq!(classes(&[("two words", true)]), Err(StyleError::BadClass("two words".to_string())));
    assert_eq!(classes(&[("", false)]), Err(StyleError::BadClass(String::new())));
}

#[test]
fn inline_refuses_values_that_break_out() {
    assert_eq!(inline(&[("color", "red"), ("--gap", " 4px ")]), Ok("color: red; --gap: 4px;".to_string()));
    for bad in ["red; x: y", "a}", "</style>", "a\\b", "", "  ", "a\nb"] {
        assert_eq!(inline(&[("color", bad)]), Err(StyleError::BadValue(bad.to_string())), "{bad:?}");
    }
    for bad in ["co lor", "--", "a:b", ""] {
        assert_eq!(inline(&[(bad, "red")]), Err(StyleError::BadProperty(bad.to_string())), "{bad:?}");
    }
}

#[test]
fn sheet_rules_reach_only_inside_their_scope() {
    let sheet = Sheet::new("card").unwrap().rule("p, &:hover > b", &[("color", "red")]).unwrap().rule("&", &[("margin", "0")]).unwrap();
    assert_eq!(
        sheet.css(),
        "[data-scope=\"card\"] p, [data-scope=\"card\"]:hover > b { color: red; } [data-scope=\"card\"] { margin: 0; }"
    );
    // A comma inside parentheses is part of one selector, not between two.
    let sheet = Sheet::new("card").unwrap().rule("li:is(.a, .b), &:not(.x, .y)", &[("color", "red")]).unwrap();
    assert_eq!(sheet.css(), "[data-scope=\"card\"] li:is(.a, .b), [data-scope=\"card\"]:not(.x, .y) { color: red; }");
    assert_eq!(scope("card"), Ok("card".to_string()));
    assert_eq!(Sheet::new("a b"), Err(StyleError::BadScope("a b".to_string())));
    for bad in ["p, ", "p{", "a[x=\"y\"]", "</style>"] {
        assert_eq!(Sheet::new("c").unwrap().rule(bad, &[("color", "red")]), Err(StyleError::BadValue(bad.to_string())), "{bad:?}");
    }
}

#[test]
fn text_the_css_tokenizer_would_read_past_its_end_is_refused() {
    // Each would carry the declaration or the selector on over the `;` and
    // `}` written after it, and with them every rule after it; a comment
    // in a selector also hides the `&` it holds, so `/* & */ body` was the
    // whole page's body.
    let open = ["red /*", "red /* x */", "\"red", "'red", "url(a", "calc(1px + (2px)", "a(b]", "[a", "url(a'b)c')", "URL( a\"b)c\")", "url(a(b)c)"];
    for bad in open {
        assert_eq!(inline(&[("color", bad)]), Err(StyleError::BadValue(bad.to_string())), "{bad:?}");
        assert_eq!(Sheet::new("c").unwrap().rule("&", &[("color", bad)]), Err(StyleError::BadValue(bad.to_string())), "{bad:?}");
    }
    for bad in ["/* & */ body", "p /* x */", ":not(&", "a[x", "p:is(.a, .b"] {
        assert_eq!(Sheet::new("c").unwrap().rule(bad, &[("color", "red")]), Err(StyleError::BadValue(bad.to_string())), "{bad:?}");
    }
    // Closed strings and brackets, and a closer with nothing to close, are
    // tokens that end where the text ends.
    for good in ["calc(1px + (2px))", "rgb(0 0 0 / 50%)", "\"/*(\"", "'a' \"b\"", "a)", "url(a.png)", "url( 'a(b)' )", "url(http://[::1]/a.png) 'b'"] {
        assert!(inline(&[("content", good)]).is_ok(), "{good:?}");
    }
}

#[test]
fn every_instance_attaches_the_same_style_entry() {
    // The head writes equal entries once (`head.rs`), so equal sheets from
    // many instances must make equal entries holding the sheet's text.
    let make = || Sheet::new("card").unwrap().rule("& > p", &[("color", "red")]).unwrap();
    assert_eq!(make().attach(), make().attach());
    assert_eq!(make().attach(), crate::head::style(make().css()));
    let other = Sheet::new("card").unwrap().rule("& > p", &[("color", "blue")]).unwrap();
    assert_ne!(make().attach(), other.attach());
}

#[test]
fn style_text_that_could_close_it_stays_escaped() {
    let raw = Element::node(Node::new("style").unwrap().child(Element::text("a > b { }")).unwrap());
    assert_eq!(render_to_string(&raw), "<style>a > b { }</style>");
    let hostile = Element::node(Node::new("style").unwrap().child(Element::text("</style><script>")).unwrap());
    let out = render_to_string(&hostile);
    assert_eq!(out.matches('<').count(), 2, "{out}");
    // Outside `<style>` the same text is escaped as before.
    let p = Element::node(Node::new("p").unwrap().child(Element::text("a > b")).unwrap());
    assert_eq!(render_to_string(&p), "<p>a &gt; b</p>");
}

#[test]
fn a_class_name_with_any_white_space_is_refused_also_when_it_is_off() {
    for bad in ["a b", "a\tb", "a\n", "\u{a0}a"] {
        for on in [true, false] {
            assert_eq!(classes(&[("ok", true), (bad, on)]), Err(StyleError::BadClass(bad.to_string())), "{bad:?}");
        }
    }
}

#[test]
fn a_custom_property_holds_letters_digits_and_both_dashes() {
    assert_eq!(inline(&[("--a-b_C9", "1"), ("---", "2")]), Ok("--a-b_C9: 1; ---: 2;".to_string()));
    for bad in ["--a b", "--a:b", "--a;b", "--a/b", "--é", "-x", "a_b"] {
        assert_eq!(inline(&[(bad, "red")]), Err(StyleError::BadProperty(bad.to_string())), "{bad:?}");
    }
}

#[test]
fn each_character_that_ends_a_declaration_is_refused_alone() {
    for bad in ["a;", "a{", "a}", "a<", "a\\", "a\tb", "a\u{7f}", "\"a;b\"", "/*x", "a/**/"] {
        assert_eq!(inline(&[("color", bad)]), Err(StyleError::BadValue(bad.to_string())), "{bad:?}");
    }
}

#[test]
fn a_string_ends_only_at_its_own_quote_and_a_url_only_at_its_own_bracket() {
    for bad in ["\"it's", "'a\"", "\"a' 'b\"'", "url(a[b]'c')", "url(\"a)", "url(  a'b')"] {
        assert_eq!(inline(&[("content", bad)]), Err(StyleError::BadValue(bad.to_string())), "{bad:?}");
    }
    for good in ["\"it's\"", "'say \"a\"'", "url(\"a(b\")", "url(  'a(b')", "url(a[b])", "a / b", "[a] (b)"] {
        assert_eq!(inline(&[("content", good)]), Ok(format!("content: {good};")), "{good:?}");
    }
}

#[test]
fn a_selector_is_scoped_at_every_mark_and_parted_only_between_selectors() {
    let css = |selectors: &str| {
        let sheet = Sheet::new("c").unwrap().rule(selectors, &[("color", "red")]);
        sheet.map(|sheet| sheet.css().to_string())
    };
    assert_eq!(css("& + &").unwrap(), "[data-scope=\"c\"] + [data-scope=\"c\"] { color: red; }");
    assert_eq!(css("a[x,y], b").unwrap(), "[data-scope=\"c\"] a[x,y], [data-scope=\"c\"] b { color: red; }");
    assert_eq!(css(" p ").unwrap(), "[data-scope=\"c\"] p { color: red; }");
    for bad in ["", ",p", "p,,b", "a[x='y']"] {
        assert_eq!(css(bad), Err(StyleError::BadValue(bad.to_string())), "{bad:?}");
    }
    for bad in ["", "a\"b", "1a", "a]"] {
        assert_eq!(scope(bad), Err(StyleError::BadScope(bad.to_string())), "{bad:?}");
    }
}
