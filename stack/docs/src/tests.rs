// Copyright 2026 Open Rattle contributors
// SPDX-License-Identifier: Apache-2.0

use std::fs;
use std::path::PathBuf;

use crate::links::{Links, Place};
use crate::page;
use crate::run;
use crate::search;
use crate::source::{self, Item, Module};

fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("docs-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn names(items: &[Item]) -> Vec<String> {
    items.iter().map(|i| format!("{} {}", i.kind, i.name)).collect()
}

const SAMPLE: &str = r#"//! The crate.
//!
//! Second paragraph.

use std::fmt;

/// Adds.
///
/// Two lines.
#[inline]

pub fn add(a: u8, b: u8) -> u8 {
    /// Not an item: inside a function.
    pub fn inner() {}
    a + b
}

/// A long one.
pub fn long<T>(
    first: [u8; 2],
    second: T,
) -> T
where
    T: Copy,
{
    second
}

//// A plain comment, not a doc.
pub(crate) fn hidden() {}
fn private() {}

/// The limit.
//// Not part of it.
pub const LIMIT: [u8; 2] = [1, 2];

/// A point.
pub struct Point {
    pub x: u8,
}

impl Point {
    /// Makes one.
    pub fn new() -> Self { Point { x: 0 } }
    fn helper() {}
}

impl fmt::Display for Point {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result { Ok(()) }
}

pub mod child;
mod secret;
"#;

#[test]
fn public_items_are_listed_with_their_docs_and_declarations() {
    let module = source::parse(SAMPLE);
    assert_eq!(module.doc, "The crate.\n\nSecond paragraph.");
    assert_eq!(module.mods, ["child"]);
    assert_eq!(names(&module.items), ["fn add", "fn long", "const LIMIT", "struct Point", "fn Point::new", "mod child"]);
    let add = &module.items[0];
    assert_eq!(add.doc, "Adds.\n\nTwo lines.");
    assert_eq!(add.signature, "pub fn add(a: u8, b: u8) -> u8");
    assert_eq!(module.items[1].signature, "pub fn long<T>(\n    first: [u8; 2],\n    second: T,\n) -> T\nwhere\n    T: Copy,");
    assert_eq!(module.items[2].doc, "The limit.");
    assert_eq!(module.items[2].signature, "pub const LIMIT: [u8; 2]");
    assert_eq!(module.items[3].signature, "pub struct Point");
    assert_eq!(module.items[4].doc, "Makes one.");
    assert_eq!(module.items[4].signature, "pub fn new() -> Self");
    assert_eq!(module.items[5].doc, "");
}

#[test]
fn braces_in_comments_strings_and_chars_are_not_code() {
    let text = r##"pub fn tricky() {
    let a = "}{ \" }";
    let b = '}';
    let c = '\'';
    let d = r#"} " }"#;
    let e = br"}\";
    /* } /* } */ } */
    // }
    let f: &'static str = "x";
    pub fn nested() {}
}

pub fn after() {}

pub fn multi() {
    let s = "line one }
line two }";
    pub fn still_inside() {}
}

pub fn last() {}
"##;
    let module = source::parse(text);
    assert_eq!(names(&module.items), ["fn tricky", "fn after", "fn multi", "fn last"]);
}

#[test]
fn every_word_from_the_source_is_escaped() {
    let doc = "Uses `Vec<u8>` & <b>bold</b>.\n\n- one `a`\n  more\n- two\n\n```\nlet x = \"<script>\";\n```\nA ` lone tick.";
    let html = page::doc_html(doc, &Place { links: &Links::default(), module: &[], owner: None });
    assert_eq!(
        html,
        "<p>Uses <code>Vec&lt;u8&gt;</code> &amp; &lt;b&gt;bold&lt;/b&gt;.</p>\n<ul>\n<li>one <code>a</code> more</li>\n<li>two</li>\n</ul>\n\
<pre><code>let x = &quot;&lt;script&gt;&quot;;</code></pre>\n<p>A ` lone tick.</p>\n"
    );
    let module = source::parse("/// <img onerror=x>\npub fn f<T: Into<u8>>(x: T) {}\n");
    let text = page::render("k", &[], &module, &Links::default());
    assert!(text.contains("&lt;img onerror=x&gt;") && text.contains("pub fn f&lt;T: Into&lt;u8&gt;&gt;(x: T)"), "{text}");
    assert!(!text.contains("<img") && !text.contains("<T"), "{text}");
}

#[test]
fn each_public_module_gets_a_page_linked_from_its_parent() {
    let dir = folder("crate").join("my-crate");
    fs::create_dir_all(dir.join("src/a")).unwrap();
    fs::write(dir.join("src/lib.rs"), "//! Root.\npub mod a;\nmod hidden;\npub mod inline {\n    pub fn g() {}\n}\n").unwrap();
    fs::write(dir.join("src/a.rs"), "//! A.\npub mod b;\n/// F.\npub fn f() {}\n").unwrap();
    fs::write(dir.join("src/a/b.rs"), "//! B.\n").unwrap();
    let out = dir.join("doc");
    let pages = run::generate(&dir, &out).unwrap();
    assert_eq!(pages, ["index.html", "my_crate.a.html", "my_crate.a.b.html", "search-index.js", "search.js"]);
    let mut written: Vec<String> = fs::read_dir(&out).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    written.sort();
    assert_eq!(written, ["index.html", "my_crate.a.b.html", "my_crate.a.html", "search-index.js", "search.js"]);
    let index = fs::read_to_string(out.join("index.html")).unwrap();
    assert!(index.contains("<a href=\"my_crate.a.html\">a</a>") && !index.contains("hidden"), "{index}");
    let a = fs::read_to_string(out.join("my_crate.a.html")).unwrap();
    assert!(a.contains("<a href=\"my_crate.a.b.html\">b</a>") && a.contains("<section id=\"fn.f\">") && a.contains("<p>F.</p>"), "{a}");
    assert!(fs::read_to_string(out.join("my_crate.a.b.html")).unwrap().contains("<p>B.</p>"));
}

#[test]
fn a_missing_module_file_stops_the_run_before_any_page() {
    let dir = folder("broken").join("k");
    fs::create_dir_all(dir.join("src/both")).unwrap();
    fs::write(dir.join("src/lib.rs"), "pub mod gone;\n").unwrap();
    let out = dir.join("doc");
    let error = run::generate(&dir, &out).unwrap_err();
    assert!(error.contains("module gone"), "{error}");
    assert!(!out.exists());
    fs::write(dir.join("src/lib.rs"), "pub mod both;\n").unwrap();
    fs::write(dir.join("src/both.rs"), "").unwrap();
    fs::write(dir.join("src/both/mod.rs"), "").unwrap();
    assert!(run::generate(&dir, &out).unwrap_err().contains("both"));
    assert!(!out.exists());
    fs::remove_file(dir.join("src/both.rs")).unwrap();
    assert!(run::generate(&dir, &dir.join("src/doc")).unwrap_err().contains("inside the crate's src"));
    assert!(!dir.join("src/doc").exists());
    assert_eq!(run::generate(&dir, &out).unwrap(), ["index.html", "k.both.html", "search-index.js", "search.js"]);
}

fn path(text: &str) -> Vec<String> {
    text.split("::").filter(|w| !w.is_empty()).map(|w| w.to_string()).collect()
}

/// A crate with `a` and `a::b`, and two items named `twin`.
fn modules() -> Vec<(Vec<String>, Module)> {
    let root = "//! Root.\npub mod a;\npub struct Top {}\nimpl Top {\n    /// Makes \"one\".\n    pub fn new() -> Self { Top {} }\n}\n";
    let a = "//! A.\npub mod b;\npub fn twin() {}\npub mod twin {}\npub struct Top {}\n#[cfg(unix)]\npub fn both() {}\n#[cfg(windows)]\npub fn both() {}\npub fn deeper() {}\n";
    let b = "//! B.\n/// First\n/// line. </script>\n///\n/// Second.\npub const DEEP: u8 = 1;\n";
    [("", root), ("a", a), ("a::b", b)].into_iter().map(|(at, text)| (path(at), source::parse(text))).collect()
}

#[test]
fn a_path_is_read_from_the_module_of_its_comment() {
    let links = Links::new("k", &modules());
    let href = |module: &str, owner: Option<&str>, text: &str| -> String {
        let module = path(module);
        let place = Place { links: &links, module: &module, owner };
        place.href(text).unwrap_or("none").to_string()
    };
    for (module, text, want) in [
        ("", "Top", "index.html#struct.Top"),
        ("a", "Top", "k.a.html#struct.Top"),
        ("a", "super::Top", "index.html#struct.Top"),
        ("a::b", "super::super::Top::new", "index.html#fn.Top.new"),
        ("a::b", "crate::Top::new()", "index.html#fn.Top.new"),
        ("a::b", "self::DEEP", "k.a.b.html#const.DEEP"),
        ("", "a::b", "k.a.b.html"),
        ("a", "b::DEEP", "k.a.b.html#const.DEEP"),
        ("a", "crate", "index.html"),
        ("", "mod@a", "k.a.html"),
        ("a::b", "super", "k.a.html"),
        ("a", "both", "k.a.html#fn.both"),
        // Two items: only a word for the kind chooses one.
        ("a", "twin", "none"),
        ("a", "twin()", "k.a.html#fn.twin"),
        ("a", "mod@twin", "k.a.html#mod.twin"),
        ("a", "fn@twin", "k.a.html#fn.twin"),
        ("a", "struct@twin", "none"),
        ("a", "odd@twin", "none"),
        // Nothing of that name from there, or no path at all.
        ("", "DEEP", "none"),
        ("a::b", "Top", "none"),
        ("", "super::Top", "none"),
        ("", "Self::new", "none"),
        ("", "a::", "none"),
        ("", "", "none"),
        ("", "0", "none"),
        ("", "Top Top", "none"),
    ] {
        assert_eq!(href(module, None, text), want, "{text} from {module:?}");
    }
    assert_eq!(href("", Some("Top"), "Self::new"), "index.html#fn.Top.new");
    assert_eq!(href("", Some("Top"), "Self"), "index.html#struct.Top");
}

#[test]
fn links_in_doc_text_lead_to_items_and_web_addresses_only() {
    let links = Links::new("k", &modules());
    let place = Place { links: &links, module: &[], owner: Some("Top") };
    let html = |text: &str| -> String {
        let html = page::doc_html(text, &place);
        html.strip_prefix("<p>").and_then(|h| h.strip_suffix("</p>\n")).unwrap_or(&html).to_string()
    };
    for (text, want) in [
        ("See [`Top`].", "See <a href=\"index.html#struct.Top\"><code>Top</code></a>."),
        ("[Self::new]", "<a href=\"index.html#fn.Top.new\">Self::new</a>"),
        ("[`struct@Top`]", "<a href=\"index.html#struct.Top\"><code>Top</code></a>"),
        ("[a <b> `c`](a::b)", "<a href=\"k.a.b.html\">a &lt;b&gt; <code>c</code></a>"),
        ("[the\ntype][Top]", "<a href=\"index.html#struct.Top\">the\ntype</a>"),
        ("[x](https://a.b/c_(d)?e=\"&f)", "<a href=\"https://a.b/c_(d)?e=&quot;&amp;f\">x</a>"),
        ("[x](http://a.b)", "<a href=\"http://a.b\">x</a>"),
        // These stay as they are written.
        ("[x](javascript:alert(1))", "[x](javascript:alert(1))"),
        ("[x](https://a.b c)", "[x](https://a.b c)"),
        ("[`Gone`] and [0, 1]", "[<code>Gone</code>] and [0, 1]"),
        ("`[Top]`", "<code>[Top]</code>"),
        ("v[[Top]", "v[<a href=\"index.html#struct.Top\">Top</a>"),
        ("[Top", "[Top"),
        ("[Top](", "[Top]("),
    ] {
        assert_eq!(html(text), want, "{text}");
    }
    assert_eq!(html("- [Top]\n- b"), "<ul>\n<li><a href=\"index.html#struct.Top\">Top</a></li>\n<li>b</li>\n</ul>\n");
    assert_eq!(html("```\n[Top]\n```"), "<pre><code>[Top]</code></pre>\n");
}

#[test]
fn the_search_list_has_every_module_and_item_with_its_place() {
    let list = search::index("k", &modules());
    let want = [
        "const docsIndex = [",
        r#"["crate","k","index.html","Root."],"#,
        r#"["struct","k::Top","index.html#struct.Top",""],"#,
        r#"["fn","k::Top::new","index.html#fn.Top.new","Makes \"one\"."],"#,
        r#"["mod","k::a","k.a.html","A."],"#,
        r#"["fn","k::a::twin","k.a.html#fn.twin",""],"#,
        r#"["mod","k::a::twin","k.a.html#mod.twin",""],"#,
        r#"["struct","k::a::Top","k.a.html#struct.Top",""],"#,
        r#"["fn","k::a::both","k.a.html#fn.both",""],"#,
        r#"["fn","k::a::deeper","k.a.html#fn.deeper",""],"#,
        r#"["mod","k::a::b","k.a.b.html","B."],"#,
        r#"["const","k::a::b::DEEP","k.a.b.html#const.DEEP","First line. \u003c/script>"],"#,
        "];",
    ];
    assert_eq!(list.lines().collect::<Vec<_>>(), want);
    let long = source::parse(&format!("//! {}\\ é\n", "é".repeat(search::MAX_SUMMARY)));
    let line = search::index("k", &[(Vec::new(), long)]);
    assert!(line.contains(&format!("\"{}…\"", "é".repeat(search::MAX_SUMMARY - 1))), "{line}");
    let slash = source::parse("//! a\\b\n");
    assert!(search::index("k", &[(Vec::new(), slash)]).contains(r#""a\\b""#));
}

/// Runs the search script and the list in Node. Every runner of CI has
/// Node, so there it has to be found; elsewhere the test says that it ran
/// nothing.
#[test]
fn a_search_finds_names_the_best_match_first() {
    let queries = ["top", "TOP new", "a::top", "deep", "ee", "k", "b", "gone", " : ", "deep a", "t", "p"];
    let program = format!(
        "{}{}for (const q of {:?}) console.log(docsFind(docsIndex, q).map((e) => e[1]).join(\" \"));\n",
        search::index("k", &modules()),
        search::SCRIPT,
        queries
    );
    let dir = folder("search");
    fs::write(dir.join("search.js"), program).unwrap();
    let node = std::env::var("NODE").unwrap_or_else(|_| "node".to_string());
    let run = match std::process::Command::new(node).arg(dir.join("search.js")).output() {
        Ok(run) => run,
        Err(e) if std::env::var_os("CI").is_none() => {
            eprintln!("not run: node: {e}");
            return;
        }
        Err(e) => panic!("node: {e}"),
    };
    assert!(run.status.success(), "{}", String::from_utf8_lossy(&run.stderr));
    let found = String::from_utf8(run.stdout).unwrap();
    let want = [
        // The name itself, the shorter path first, and then a path with it.
        "k::Top k::a::Top k::Top::new",
        "k::Top::new",
        "k::a::Top",
        "k::a::b::DEEP k::a::deeper",
        "k::a::deeper k::a::b::DEEP",
        "k k::a k::Top k::a::b k::a::Top k::a::both k::a::twin k::a::twin k::Top::new k::a::deeper k::a::b::DEEP",
        "k::a::b k::a::both k::a::b::DEEP",
        "",
        "",
        // The last word is the name that is looked for.
        "k::a::deeper k::a::b::DEEP",
        // A name that starts with it, one that has it, and a path.
        "k::Top k::a::Top k::a::twin k::a::twin k::a::both k::Top::new",
        "k::Top k::a::Top k::a::deeper k::a::b::DEEP k::Top::new",
    ];
    assert_eq!(found.lines().collect::<Vec<_>>(), want);
}

#[test]
fn the_name_of_an_item_is_found_behind_the_words_before_it() {
    let text = r##"pub async fn a() {}
pub unsafe extern "C" fn b() {}
pub const fn c() -> u8 { 1 }
pub const unsafe fn d() {}
pub static mut E: u8 = 1;
pub static F: u8 = 2;
pub fn r#type() {}
pub enum G { H }
pub trait I { fn i(); }
pub type J = Vec<u8>;
pub struct K(pub u8);
pub mod inline {
    pub fn within() {}
}
pub fn _m2(a: [(u8, u8); 2]) {}
pub use x::y;
pub(super) fn l() {}
pub fn _m1(
"##;
    let module = source::parse(text);
    let want = [
        "fn a",
        "fn b",
        "fn c",
        "fn d",
        "static E",
        "static F",
        "fn type",
        "enum G",
        "trait I",
        "type J",
        "struct K",
        "mod inline",
        "fn _m2",
        "fn _m1",
    ];
    assert_eq!(names(&module.items), want);
    assert!(module.mods.is_empty());
    let signature = |name: &str| module.items.iter().find(|i| i.name == name).unwrap().signature.clone();
    assert_eq!(signature("b"), "pub unsafe extern \"C\" fn b()");
    assert_eq!(signature("E"), "pub static mut E: u8");
    assert_eq!(signature("G"), "pub enum G");
    assert_eq!(signature("J"), "pub type J = Vec<u8>");
    assert_eq!(signature("K"), "pub struct K(pub u8)");
    assert_eq!(signature("_m1"), "pub fn _m1(");
    assert_eq!(signature("_m2"), "pub fn _m2(a: [(u8, u8); 2])");
}

#[test]
fn a_signature_has_a_most_of_lines() {
    let text = |lines: usize| format!("pub fn long(\n{}) {{}}\npub fn next() {{}}\n", "    a: u8,\n".repeat(lines - 2));
    let most = source::parse(&text(source::MAX_SIGNATURE_LINES));
    assert_eq!(names(&most.items), ["fn long", "fn next"]);
    assert!(most.items[0].signature.ends_with("a: u8,\n)"), "{}", most.items[0].signature);
    assert_eq!(most.items[0].signature.lines().count(), source::MAX_SIGNATURE_LINES);
    let more = source::parse(&text(source::MAX_SIGNATURE_LINES + 1));
    assert_eq!(names(&more.items), ["fn long", "fn next"]);
    assert!(more.items[0].signature.ends_with("a: u8,"), "{}", more.items[0].signature);
    assert_eq!(more.items[0].signature.lines().count(), source::MAX_SIGNATURE_LINES);
}

#[test]
fn a_doc_comment_belongs_to_the_item_after_it() {
    let text = "/// Of the private one.
fn private() {
    //! Inside a function.
}
pub fn none() {}
///
/// Kept over
///  an attribute.
// A plain comment.
#[cfg(any(
    unix,
    feature = \"[\",
))]

pub fn kept() {}
/*
//! In a comment.
/// In a comment.
*/
pub fn after() {}
";
    let module = source::parse(text);
    assert_eq!(module.doc, "");
    let docs: Vec<(&str, &str)> = module.items.iter().map(|i| (i.name.as_str(), i.doc.as_str())).collect();
    assert_eq!(source::parse("//!\n//! A.\n//!\n").doc, "A.");
    assert_eq!(docs, [("none", ""), ("kept", "Kept over\n an attribute."), ("after", "")]);
}

#[test]
fn the_functions_of_an_impl_are_named_after_its_type() {
    let text = "pub struct W<T>(T);
impl<T: Fn() -> u8> W<T> {
    pub const LEFT_OUT: u8 = 1;
    pub fn arrow() {}
    fn private() {}
}
pub fn top() {}
impl<'a, const N: usize> V_1<'a, N> { }
impl<T> W<T>
where
    T: Copy,
{
    /// In an impl with a where clause.
    pub fn bound() {
        pub fn inner() {}
    }
    pub fn second() {}
}
#[cfg(unix)] mod private {
    pub fn within() {}
}
implements! {
    pub fn made() {}
}
pub fn last() {}
";
    let module = source::parse(text);
    assert_eq!(names(&module.items), ["struct W", "fn W::arrow", "fn top", "fn W::bound", "fn W::second", "fn last"]);
    assert_eq!(module.items[1].signature, "pub fn arrow()");
    assert_eq!(module.items[3].doc, "In an impl with a where clause.");
}

#[test]
fn a_quote_and_a_raw_string_end_where_they_end() {
    let text = r###"pub fn quotes() {
    let a = ['\'','}'];
    let b = '\u{7d}';
    let c = r##"}"# } "##;
    let d = r"
    } \";
    let e = r#loop + bar"\"}";
    let f: &'a str = '}';
    let g = "a \
        }";
    /* } */ /* { */
    pub fn inner() {}
}
pub fn after() {}
"###;
    assert_eq!(names(&source::parse(text).items), ["fn quotes", "fn after"]);
}

#[test]
fn a_page_has_the_way_to_it_and_what_it_holds() {
    let modules = modules();
    let links = Links::new("k", &modules);
    let body =
        |at: usize| -> String {
            let text = page::render("k", &modules[at].0, &modules[at].1, &links);
            assert!(text.contains(
                "<script src=\"search-index.js\" defer></script>\n<script src=\"search.js\" defer></script>\n"
            ));
            text.split_once("<body>\n").unwrap().1.to_string()
        };
    assert_eq!(
        body(0),
        "<nav><a href=\"index.html\">k</a></nav>\n<h1>Crate <code>k</code></h1>\n<p>Root.</p>\n\
<h2>Modules</h2>\n<ul>\n<li><a href=\"k.a.html\">a</a></li>\n</ul>\n<h2>Items</h2>\n\
<section id=\"struct.Top\">\n<h3><code>struct</code> Top</h3>\n<pre><code>pub struct Top</code></pre>\n</section>\n\
<section id=\"fn.Top.new\">\n<h3><code>fn</code> Top::new</h3>\n<pre><code>pub fn new() -&gt; Self</code></pre>\n\
<p>Makes &quot;one&quot;.</p>\n</section>\n</body>\n</html>\n"
    );
    let a = body(1);
    assert!(a.contains("<li><a href=\"k.a.b.html\">b</a></li>") && a.contains("<section id=\"mod.twin\">"), "{a}");
    assert!(!a.contains("<section id=\"mod.b\">"), "{a}");
    let b = body(2);
    let way = "<nav><a href=\"index.html\">k</a><a href=\"k.a.html\">a</a><a href=\"k.a.b.html\">b</a></nav>\n\
<h1>Module <code>k::a::b</code></h1>\n<p>B.</p>\n<h2>Items</h2>\n<section id=\"const.DEEP\">";
    assert!(b.starts_with(way), "{b}");
    assert_eq!(page::escape("&<>\"'é"), "&amp;&lt;&gt;&quot;&#39;é");
}

#[test]
fn self_is_the_type_of_the_item_that_the_doc_is_of() {
    let text = "/// [Self]\npub struct S {}\nimpl S {\n    /// [Self]\n    pub fn new() {}\n}\n/// [Self]\npub enum E {}\n\
/// [Self]\npub trait T {}\n/// [Self]\npub type A = u8;\n/// [Self]\npub fn f() {}\n/// [Self]\npub const C: u8 = 1;\n";
    let modules = [(Vec::new(), source::parse(text))];
    let page = page::render("k", &[], &modules[0].1, &Links::new("k", &modules));
    let docs: Vec<&str> = page.lines().filter(|l| l.starts_with("<p>")).collect();
    let to = |anchor: &str| format!("<p><a href=\"index.html#{anchor}\">Self</a></p>");
    let plain = "<p>[Self]</p>".to_string();
    assert_eq!(docs, [to("struct.S"), to("struct.S"), to("enum.E"), to("trait.T"), to("type.A"), plain.clone(), plain]);
}

#[test]
fn a_word_before_a_path_chooses_the_kind() {
    let text = "pub fn a() {}\npub struct a {}\npub fn b() {}\npub enum b {}\npub fn c() {}\npub trait c {}\n\
pub fn d() {}\npub type d = u8;\npub fn e() {}\npub mod e {}\npub const f: u8 = 1;\npub struct f {}\npub static g: u8 = 1;\npub struct g {}\npub fn h() {}\n";
    let modules = [(Vec::new(), source::parse(text))];
    let links = Links::new("k", &modules);
    let place = Place { links: &links, module: &[], owner: None };
    for (word, path, want) in [
        ("fn", "a", "fn.a"),
        ("function", "a", "fn.a"),
        ("method", "a", "fn.a"),
        ("struct", "a", "struct.a"),
        ("enum", "b", "enum.b"),
        ("trait", "c", "trait.c"),
        ("mod", "e", "mod.e"),
        ("module", "e", "mod.e"),
        ("const", "f", "const.f"),
        ("constant", "f", "const.f"),
        ("static", "g", "static.g"),
        ("type", "a", "struct.a"),
        ("type", "b", "enum.b"),
        ("type", "c", "trait.c"),
        ("type", "d", "type.d"),
        ("type", "e", "mod.e"),
        ("value", "a", "fn.a"),
        ("value", "f", "const.f"),
        ("value", "g", "static.g"),
        ("struct", "a()", "struct.a"),
    ] {
        assert_eq!(place.href(&format!("{word}@{path}")), Some(format!("index.html#{want}").as_str()), "{word}@{path}");
    }
    assert_eq!(place.href("const@a"), None);
    assert_eq!(place.href("@a"), None);
    assert_eq!((place.href("h"), place.href("odd@h")), (Some("index.html#fn.h"), None));
}

#[test]
fn doc_text_is_made_of_paragraphs_lists_and_code() {
    let html = |text: &str| page::doc_html(text, &Place { links: &Links::default(), module: &[], owner: None });
    for (text, want) in [
        ("a\n  b\n\nc", "<p>a\nb</p>\n<p>c</p>\n"),
        ("a\n- b\nc", "<p>a</p>\n<ul>\n<li>b</li>\n</ul>\n<p>c</p>\n"),
        ("- a\n\n- b", "<ul>\n<li>a</li>\n</ul>\n<ul>\n<li>b</li>\n</ul>\n"),
        ("  - a\n  - b\n    c", "<ul>\n<li>a</li>\n<li>b c</li>\n</ul>\n"),
        ("-a", "<p>-a</p>\n"),
        (
            "a\n  ```text\n- <b>\n\n    c\n  ```\nd",
            "<p>a</p>\n<pre><code>- &lt;b&gt;\n\n    c</code></pre>\n<p>d</p>\n",
        ),
        ("- a\n```\nb\n```", "<ul>\n<li>a</li>\n</ul>\n<pre><code>b</code></pre>\n"),
        ("```\n<never closed>\nb", "<pre><code>&lt;never closed&gt;\nb</code></pre>\n"),
        ("`a` b `c`", "<p><code>a</code> b <code>c</code></p>\n"),
        ("", ""),
    ] {
        assert_eq!(html(text), want, "{text}");
    }
}

#[test]
fn a_link_ends_at_its_own_bracket() {
    let links = Links::new("k", &modules());
    let place = Place { links: &links, module: &[], owner: None };
    for (text, want) in [
        ("[`a]b`](Top)", "<a href=\"index.html#struct.Top\"><code>a]b</code></a>"),
        ("[a [b] c](Top) d", "<a href=\"index.html#struct.Top\">a [b] c</a> d"),
        ("[x]( `Top` )", "<a href=\"index.html#struct.Top\">x</a>"),
        ("[x][`Top`] y", "<a href=\"index.html#struct.Top\">x</a> y"),
        ("[a [Top] c](Top)", "<a href=\"index.html#struct.Top\">a [Top] c</a>"),
        ("[struct@Top](struct@Top)", "<a href=\"index.html#struct.Top\">struct@Top</a>"),
        ("[struct@Top](Top)", "<a href=\"index.html#struct.Top\">struct@Top</a>"),
        (
            "[struct@Top] and [Top]",
            "<a href=\"index.html#struct.Top\">Top</a> and <a href=\"index.html#struct.Top\">Top</a>",
        ),
        ("[https://a.b]", "[https://a.b]"),
        ("[x][https://a.b]", "[x][https://a.b]"),
        ("[x](https://a.b\u{7})", "[x](https://a.b\u{7})"),
        ("[x](https:/a.b)", "[x](https:/a.b)"),
    ] {
        assert_eq!(page::doc_html(text, &place), format!("<p>{want}</p>\n"), "{text}");
    }
}

#[test]
fn a_crate_is_found_by_its_files() {
    let dir = folder("files").join("k");
    fs::create_dir_all(dir.join("src/a/c")).unwrap();
    let paths = |dir: &std::path::Path| -> Vec<String> {
        run::read_crate(dir)
            .unwrap()
            .iter()
            .map(|(path, module)| format!("{} {}", path.join("::"), module.doc))
            .collect()
    };
    assert!(run::read_crate(&dir).unwrap_err().contains("no src/lib.rs or src/main.rs"));
    fs::write(dir.join("src/main.rs"), "//! Main.\npub mod a;\npub mod z;\n").unwrap();
    fs::write(dir.join("src/a/mod.rs"), "//! A.\npub mod c;\n").unwrap();
    fs::write(dir.join("src/a/c.rs"), "//! C.\npub mod d;\n").unwrap();
    fs::write(dir.join("src/a/c/d.rs"), "//! D.\n").unwrap();
    fs::write(dir.join("src/z.rs"), "//! Z.\n").unwrap();
    assert_eq!(paths(&dir), [" Main.", "a A.", "a::c C.", "a::c::d D.", "z Z."]);
    fs::write(dir.join("src/lib.rs"), "//! Lib.\n").unwrap();
    assert_eq!(paths(&dir), [" Lib."]);
    fs::write(dir.join("src/lib.rs"), "pub mod é;\n").unwrap();
    assert!(run::read_crate(&dir).unwrap_err().contains("module name é is not an identifier"));
    let large = fs::File::create(dir.join("src/lib.rs")).unwrap();
    large.set_len(run::MAX_FILE + 1).unwrap();
    assert!(run::read_crate(&dir).unwrap_err().contains("larger than"));
}

#[test]
fn a_crate_has_a_most_of_modules() {
    let dir = folder("most").join("k");
    fs::create_dir_all(dir.join("src")).unwrap();
    let mut root = String::new();
    for i in 1..run::MAX_MODULES {
        root.push_str(&format!("pub mod m{i};\n"));
        fs::write(dir.join(format!("src/m{i}.rs")), "").unwrap();
    }
    fs::write(dir.join("src/lib.rs"), &root).unwrap();
    assert_eq!(run::read_crate(&dir).unwrap().len(), run::MAX_MODULES);
    root.push_str("pub mod more;\n");
    fs::write(dir.join("src/lib.rs"), &root).unwrap();
    fs::write(dir.join("src/more.rs"), "").unwrap();
    assert!(run::read_crate(&dir).unwrap_err().contains("more than 2000 modules"));
}

#[test]
fn a_crate_is_named_after_its_folder() {
    let dir = folder("names");
    for (name, want) in [("my-crate", Some("my_crate")), ("_a1", Some("_a1")), ("1a", None), ("a.b", None)] {
        fs::create_dir_all(dir.join(name)).unwrap();
        assert_eq!(run::crate_name(&dir.join(name)).ok().as_deref(), want, "{name}");
    }
    assert!(run::crate_name(&dir.join("missing")).is_err());
}

#[test]
fn a_second_run_replaces_the_pages() {
    let dir = folder("again").join("k");
    fs::create_dir_all(dir.join("src")).unwrap();
    let out = dir.join("doc/api");
    for text in ["First.", "Second."] {
        fs::write(dir.join("src/lib.rs"), format!("//! {text}\n")).unwrap();
        run::generate(&dir, &out).unwrap();
        assert!(fs::read_to_string(out.join("index.html")).unwrap().contains(&format!("<p>{text}</p>")));
        assert!(fs::read_to_string(out.join("search-index.js")).unwrap().contains(text));
        assert_eq!(fs::read_to_string(out.join("search.js")).unwrap(), search::SCRIPT);
    }
}

#[test]
fn a_summary_is_one_line_of_plain_characters() {
    let summary = |doc: &str| -> String {
        let module = Module { doc: doc.to_string(), ..Module::default() };
        search::index("k", &[(Vec::new(), module)]).lines().nth(1).unwrap().to_string()
    };
    let line = |text: &str| format!("[\"crate\",\"k\",\"index.html\",\"{text}\"],");
    assert_eq!(summary("  a\n b \n\nc"), line("a b"));
    assert_eq!(summary("a\u{1}b\tc\u{2028}d\u{2029}<e"), line("a\\u0001b\\u0009c\\u2028d\\u2029\\u003ce"));
    let full = "é".repeat(search::MAX_SUMMARY);
    assert_eq!(summary(&full), line(&full));
}
