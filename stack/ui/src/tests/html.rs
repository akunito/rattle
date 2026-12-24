//! HTML to `markup!`: translate a page, compile the markup with rustc,
//! render it, and get the page back.

use crate::html::{Flag, to_markup, to_markup_keeping_whitespace};

// A build with Rattle leaves the test below and what only it uses out: its std has no `std::process::Command`, and there is no rustc to run.
// `panic` is "abort" there and "unwind" under rustc, so the attribute keeps it under rustc only (stack/rattle.sh).

/// Pages already in the form the renderer writes, so rendering the
/// translated markup must give each back byte for byte.
#[cfg(panic = "unwind")]
const PAGES: [&str; 6] = [
    "<main class=\"app\" data-page=\"todo\"><h1>Todo &lt;list&gt;</h1><ul aria-label=\"Items\"><li class=\"done\"><input type=\"checkbox\" checked=\"\"><label for=\"milk\">Milk &amp; \"eggs\"</label></li></ul></main>",
    "<svg viewBox=\"0 0 10 10\" xmlns=\"http://www.w3.org/2000/svg\"><circle cx=\"5\" cy=\"5\" r=\"4\"></circle><g id=\"g\"><rect width=\"2\" height=\"2\"></rect></g></svg>",
    "<p title=\"it&#39;s &quot;q&quot;\">a<br>b<em>c</em> é ✓</p>",
    "<table><tbody><tr><td colspan=\"2\">x</td></tr></tbody></table>",
    "<div hidden=\"\" tabindex=\"-1\" role=\"dialog\" aria-modal=\"true\"><button type=\"submit\" disabled=\"\">Go</button></div>",
    "<ul><li key=\"k\" data-id=\"7\" onclick=\"go()\">x</li></ul>",
];

/// Compiles `exprs` (each a `markup!` call) into a program that prints
/// each rendered tree on its own line, runs it, and returns the lines.
#[cfg(panic = "unwind")]
fn render_compiled(exprs: &[String]) -> Vec<String> {
    let dir = std::env::current_exe().unwrap().parent().unwrap().to_path_buf();
    let rlib = dir.join("libui.rlib");
    assert!(rlib.exists(), "no {}: run through stack/test.sh", rlib.display());
    let scratch = super::Scratch::new("html");
    let work = &scratch.0;
    let mut program = String::from("#![recursion_limit = \"512\"]\nuse ui::markup;\nfn main() {\n");
    for expr in exprs {
        program.push_str(&format!("    let page = {expr};\n"));
        program.push_str("    println!(\"{}\", ui::render::render_to_string(&page.unwrap()));\n");
    }
    program.push_str("}\n");
    std::fs::write(work.join("pages.rs"), &program).unwrap();
    let built = std::process::Command::new("rustc")
        .args(["--edition", "2024", "--crate-type", "bin", "-o"])
        .arg(work.join("pages"))
        .arg("--extern")
        .arg(format!("ui={}", rlib.display()))
        .arg(work.join("pages.rs"))
        .output()
        .unwrap();
    assert!(built.status.success(), "{program}\n{}", String::from_utf8_lossy(&built.stderr));
    let ran = std::process::Command::new(work.join("pages")).output().unwrap();
    assert!(ran.status.success());
    String::from_utf8(ran.stdout).unwrap().lines().map(str::to_string).collect()
}

#[test]
#[cfg(panic = "unwind")]
fn translated_html_compiles_and_renders_back_to_the_same_page() {
    let mut exprs = Vec::new();
    for page in PAGES {
        let translation = to_markup(page);
        assert_eq!(translation.flags, [], "{page}");
        exprs.push(translation.code.trim_end().to_string());
    }
    // Written loosely, it still comes back in the renderer's form.
    let loose = to_markup("<!DOCTYPE html>\n<DIV Class='a b' hidden>\n  <P>x &amp; y<!-- note --></P>\n</DIV>");
    assert_eq!(loose.flags, [Flag::Doctype, Flag::Comment]);
    exprs.push(loose.code.trim_end().to_string());

    let rendered = render_compiled(&exprs);
    let mut wanted: Vec<String> = PAGES.iter().map(|page| page.to_string()).collect();
    wanted.push("<div class=\"a b\" hidden=\"\"><p>x &amp; y</p></div>".to_string());
    let rendered = rendered.join("\n");
    assert_eq!(rendered, wanted.join("\n"));
}

#[test]
fn unsupported_parts_are_flagged_and_the_rest_is_kept() {
    let t = to_markup("<div>\n  <my-widget><b>x</b></my-widget>\n  <p @click=\"f\" id=a ID=b>&bogus; &copy;</p>\n</span></div>");
    assert_eq!(
        t.flags,
        [
            Flag::UnknownEntity("&bogus;".into()),
            Flag::StrayClose("span".into()),
            Flag::UnknownTag("my-widget".into()),
            Flag::BadAttribute("@click".into()),
            Flag::DuplicateAttribute("ID".into()),
        ]
    );
    assert_eq!(
        t.code,
        "markup!(div {\n    // <my-widget> is not a known tag; its children follow\n    b { \"x\" }\n    p { id: \"a\", \"&bogus; ©\" }\n})\n"
    );

    let t = to_markup("<ul><li>one<li>two</ul>stray");
    assert_eq!(
        t.flags,
        [Flag::Unclosed("li".into()), Flag::Unclosed("li".into()), Flag::TextOutsideElement("stray".into())]
    );

    let t = to_markup_keeping_whitespace("<p>\n  <b>x</b>\n</p>");
    assert_eq!(t.code, "markup!(p {\n    \"\\n  \"\n    b { \"x\" }\n    \"\\n\"\n})\n");
    let t = to_markup("<pre>\n  a\n</pre><textarea>a &lt; b</textarea><script>if (a < b && c) {}</script>");
    assert_eq!(
        t.code,
        "markup!(pre { \"\\n  a\\n\" })\nmarkup!(textarea { \"a < b\" })\nmarkup!(script { \"if (a < b && c) {}\" })\n"
    );
}

#[test]
fn textarea_text_is_not_ended_by_a_longer_tag_name() {
    let t = to_markup("<textarea>one</textarea-extra>two</TeXtArEa ><p>after</p>");
    assert_eq!(t.flags, []);
    assert_eq!(
        t.code,
        "markup!(textarea { \"one</textarea-extra>two\" })\nmarkup!(p { \"after\" })\n"
    );
}

/// What the HTML becomes, with nothing flagged.
fn clean(html: &str) -> String {
    let translation = to_markup(html);
    assert_eq!(translation.flags, [], "{html}");
    translation.code
}

#[test]
fn entities_are_read_and_unknown_ones_stay() {
    assert_eq!(
        clean("<p>&amp;&lt;&gt;&quot;&apos;&copy;&reg;&hellip;&mdash;&ndash;&#65;&#x42;&#X43;&nbsp;</p>"),
        "markup!(p { \"&<>\\\"'©®…—–ABC\\u{a0}\" })\n"
    );
    // An ampersand that begins no entity is only an ampersand.
    assert_eq!(clean("<p title='a & b'>x & y; &; &a b;</p>"), "markup!(p { title: \"a & b\", \"x & y; &; &a b;\" })\n");
    let t = to_markup("<p>&#x; &#1114112;</p>");
    assert_eq!(t.flags, [Flag::UnknownEntity("&#x;".into()), Flag::UnknownEntity("&#1114112;".into())]);
    assert_eq!(t.code, "markup!(p { \"&#x; &#1114112;\" })\n");
}

#[test]
fn attributes_are_read_in_each_way_html_writes_them() {
    assert_eq!(
        clean("<input type=checkbox checked data-x='1' value=\"a &amp; b\"/><p>x</p>"),
        "markup!(input { r#type: \"checkbox\", checked: true, \"data-x\": \"1\", value: \"a & b\" })\nmarkup!(p { \"x\" })\n"
    );
    assert_eq!(
        clean("<a href=x/y?a=1&amp;b title = \"t>'\" viewbox=0 aria-label=''>q</a>"),
        "markup!(a { href: \"x/y?a=1&b\", title: \"t>'\", viewBox: \"0\", aria_label: \"\", \"q\" })\n"
    );
    assert_eq!(clean("<div/><use xlink:href='#a'></use>"), "markup!(div {})\nmarkup!(r#use { \"xlink:href\": \"#a\" })\n");
}

#[test]
fn elements_that_hold_text_are_read_to_their_end_tag() {
    assert_eq!(
        clean("<title>a &amp; <i>b</title><style>a &amp; <i>b</style><script src=a.js></script><textarea>\n</textarea>"),
        "markup!(title { \"a & <i>b\" })\nmarkup!(style { \"a &amp; <i>b\" })\nmarkup!(script { src: \"a.js\" })\nmarkup!(textarea { \"\\n\" })\n"
    );
    assert_eq!(clean("<p>1 < 2<br>3 <4</p>"), "markup!(p {\n    \"1 < 2\"\n    br {}\n    \"3 <4\"\n})\n");
}

#[test]
fn an_element_left_open_ends_with_its_parent() {
    let t = to_markup("<ul><li>one<li>two</ul><p>x");
    assert_eq!(t.flags, [Flag::Unclosed("li".into()), Flag::Unclosed("li".into()), Flag::Unclosed("p".into())]);
    assert_eq!(
        t.code,
        "markup!(ul {\n    li {\n        \"one\"\n        li { \"two\" }\n    }\n})\nmarkup!(p { \"x\" })\n"
    );
}

#[test]
fn comments_become_comments_of_one_line() {
    let t = to_markup("<!-- a\n   b --><p><!--c--></p><!--d");
    assert_eq!(t.flags, [Flag::Comment, Flag::Comment, Flag::Comment]);
    assert_eq!(t.code, "// <!-- a b -->\nmarkup!(p {\n    // <!-- c -->\n})\n// <!-- d -->\n");
}

#[test]
fn only_the_indentation_of_the_page_is_dropped() {
    assert_eq!(
        clean("<p>\n  <b>a</b> <i>b</i>\n</p>"),
        "markup!(p {\n    b { \"a\" }\n    \" \"\n    i { \"b\" }\n})\n"
    );
    let t = to_markup("<div>\n  <my-box>\n    <b>x</b>\n  </my-box>\n</div>");
    assert_eq!(
        t.code,
        "markup!(div {\n    // <my-box> is not a known tag; its children follow\n    b { \"x\" }\n})\n",
        "also inside a tag that is not known"
    );
    let t = to_markup("<pre><b>\n</b><my-x>\n</my-x></pre>");
    assert_eq!(
        t.code,
        "markup!(pre {\n    b { \"\\n\" }\n    // <my-x> is not a known tag; its children follow\n    \"\\n\"\n})\n",
        "but nowhere inside pre"
    );
    let t = to_markup("<my-app>loose<b>x</b>\n<other-one><i>y</i></other-one></my-app>");
    assert_eq!(
        t.flags,
        [Flag::UnknownTag("my-app".into()), Flag::TextOutsideElement("loose".into()), Flag::UnknownTag("other-one".into())]
    );
    assert_eq!(t.code, "markup!(b { \"x\" })\nmarkup!(i { \"y\" })\n");
}
