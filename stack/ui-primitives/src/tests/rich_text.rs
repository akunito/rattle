use crate::rich_text::{Document, Kind, Link, Marks, Place, RichText, UNDO_STEPS};
use std::time::{Duration, Instant};
use ui::render::render_to_string;

/// The HTML of the editor's document, with only its tags, links and text.
fn shown(editor: &RichText) -> String {
    plain(&saved(editor.document()))
}

fn saved(document: &Document) -> String {
    document.view().unwrap().iter().map(render_to_string).collect()
}

fn plain(html: &str) -> String {
    let mut html = html.replace(" style=\"white-space:pre-wrap\"", "").replace(" rel=\"noopener noreferrer\"", "");
    for part in ["line", "list", "link", "em", "strong"] {
        html = html.replace(&format!(" data-part=\"{part}\""), "");
    }
    html
}

fn typed(text: &str) -> RichText {
    let mut editor = RichText::default();
    text.chars().for_each(|c| editor.insert(c.encode_utf8(&mut [0; 4])));
    editor
}

fn select(editor: &mut RichText, from: (usize, usize), to: (usize, usize)) {
    editor.select(Place::new(from.0, from.1), Place::new(to.0, to.1));
}

fn caret(editor: &mut RichText, line: usize, offset: usize) {
    select(editor, (line, offset), (line, offset));
}

fn at(line: usize, offset: usize) -> (Place, Place) {
    (Place::new(line, offset), Place::new(line, offset))
}

fn pasted(html: &str) -> String {
    shown(&RichText::from_html(html))
}

#[test]
fn typing_goes_where_the_caret_is_and_a_line_break_starts_a_line() {
    let mut editor = typed("Zürich 東京");
    caret(&mut editor, 0, 1);
    editor.insert("🙂");
    assert_eq!(editor.selection(), at(0, 2));
    assert_eq!(shown(&editor), "<p>Z🙂ürich 東京</p>");
    editor.insert("a\r\nb\nc");
    assert_eq!(shown(&editor), "<p>Z🙂a</p><p>b</p><p>cürich 東京</p>");
    assert_eq!(editor.selection(), at(2, 1));
    // What is selected goes, from either side.
    select(&mut editor, (2, 1), (0, 1));
    editor.insert("-");
    assert_eq!(shown(&editor), "<p>Z-ürich 東京</p>");
    // No control character gets in, and a tab does.
    editor.insert("\u{0}\u{1b}\t");
    assert_eq!(editor.document().text(), "Z-\türich 東京");
}

#[test]
fn a_place_that_does_not_exist_becomes_the_nearest() {
    let mut editor = RichText::from_html("<p>ab</p><p>cd</p>");
    caret(&mut editor, 0, 99);
    assert_eq!(editor.selection(), at(0, 2));
    caret(&mut editor, 99, 0);
    assert_eq!(editor.selection(), at(1, 2));
    editor.delete(Place::new(usize::MAX, 0), Place::new(0, usize::MAX));
    assert_eq!(shown(&editor), "<p>ab</p>");
}

#[test]
fn enter_splits_ends_a_list_and_leaves_a_heading() {
    let mut editor = typed("Title");
    editor.set_kind(Kind::Heading1);
    editor.split();
    editor.insert("Text");
    assert_eq!(shown(&editor), "<h1>Title</h1><p>Text</p>");
    caret(&mut editor, 0, 2);
    editor.split();
    assert_eq!(shown(&editor), "<h1>Ti</h1><h1>tle</h1><p>Text</p>");

    for (kind, list) in [(Kind::Bullet, "ul"), (Kind::Numbered, "ol")] {
        let mut editor = typed("one");
        editor.set_kind(kind);
        editor.split();
        editor.insert("two");
        editor.split();
        assert_eq!(shown(&editor), format!("<{list}><li>one</li><li>two</li><li><br></li></{list}>"));
        editor.split();
        assert_eq!(shown(&editor), format!("<{list}><li>one</li><li>two</li></{list}><p><br></p>"));
        assert_eq!(editor.selection(), at(2, 0));
    }
}

#[test]
fn several_lines_at_once_go_on_as_items_and_not_as_headings() {
    for (kind, want) in [
        (Kind::Heading1, "<h1>Tix</h1><p>ytle</p>"),
        (Kind::Bullet, "<ul><li>Tix</li><li>ytle</li></ul>"),
        (Kind::Numbered, "<ol><li>Tix</li><li>ytle</li></ol>"),
    ] {
        let mut editor = typed("Title");
        editor.set_kind(kind);
        caret(&mut editor, 0, 2);
        editor.insert("x\ny");
        assert_eq!(shown(&editor), want);
    }
}

#[test]
fn backspace_first_ends_the_item_and_then_joins_the_lines() {
    let mut editor = RichText::from_html("<p>a</p><ol><li>b</li></ol>");
    caret(&mut editor, 1, 0);
    editor.delete_back(Place::new(0, 1));
    assert_eq!(shown(&editor), "<p>a</p><p>b</p>");
    editor.delete_back(Place::new(0, 1));
    assert_eq!(shown(&editor), "<p>ab</p>");
    assert_eq!(editor.selection(), at(0, 1));
    // At the very start there is nothing to take.
    caret(&mut editor, 0, 0);
    editor.delete_back(Place::new(0, 0));
    assert_eq!(shown(&editor), "<p>ab</p>");
    // With something selected, that goes and no more.
    select(&mut editor, (0, 2), (0, 1));
    editor.delete_back(Place::new(0, 0));
    assert_eq!(shown(&editor), "<p>a</p>");
}

#[test]
fn an_empty_line_that_goes_does_not_change_the_heading_below() {
    let mut editor = RichText::from_html("<p><br></p><h2>Title</h2>");
    editor.delete(Place::new(0, 0), Place::new(1, 0));
    assert_eq!(shown(&editor), "<h2>Title</h2>");
    // A line that was emptied stays what it was.
    let mut editor = RichText::from_html("<h1>Title</h1><p>text</p>");
    editor.delete(Place::new(0, 0), Place::new(1, 2));
    assert_eq!(shown(&editor), "<h1>xt</h1>");
}

#[test]
fn bold_and_italic_are_set_and_taken_back_on_what_is_selected() {
    let mut editor = RichText::from_html("<p>one two</p><p>three</p>");
    select(&mut editor, (0, 4), (1, 2));
    editor.toggle_bold();
    assert_eq!(shown(&editor), "<p>one <strong>two</strong></p><p><strong>th</strong>ree</p>");
    assert!(editor.marks().bold);
    // Not all of it is italic, so all of it becomes so.
    select(&mut editor, (0, 5), (0, 6));
    editor.toggle_italic();
    select(&mut editor, (0, 4), (0, 7));
    assert!(!editor.marks().italic);
    editor.toggle_italic();
    assert_eq!(shown(&editor), "<p>one <strong><em>two</em></strong></p><p><strong>th</strong>ree</p>");
    editor.toggle_italic();
    select(&mut editor, (0, 0), (1, 5));
    assert!(!editor.marks().bold);
    editor.toggle_bold();
    editor.toggle_bold();
    // Runs that became alike are one again.
    assert_eq!(editor.document(), RichText::from_html("<p>one two</p><p>three</p>").document());
}

#[test]
fn a_mark_chosen_with_nothing_selected_holds_until_the_caret_moves() {
    let mut editor = typed("a");
    editor.toggle_bold();
    assert!(editor.marks().bold);
    editor.insert("b");
    // The renderer says again where the caret already is.
    let (anchor, head) = editor.selection();
    editor.select(anchor, head);
    editor.insert("c");
    editor.toggle_bold();
    editor.insert("d");
    assert_eq!(shown(&editor), "<p>a<strong>bc</strong>d</p>");
    // Typing goes on as the character before it.
    caret(&mut editor, 0, 3);
    assert!(editor.marks().bold);
    editor.toggle_italic();
    caret(&mut editor, 0, 0);
    assert_eq!(editor.marks(), Marks::default());
}

#[test]
fn a_link_leads_only_to_a_safe_address() {
    for good in ["https://example.com/a?b=c#d", "HTTP://example.com", "mailto:a@example.com", "tel:+41", "/path", " /a "] {
        assert_eq!(Link::new(good).unwrap().as_str(), good.trim(), "{good}");
    }
    let bad = [
        "javascript:alert(1)", "JavaScript:alert(1)", "java\tscript:alert(1)", "\u{1}javascript:alert(1)", "vbscript:x",
        "data:text/html,x", "file:///etc/passwd", "//example.com", "/\\example.com", "example.com", "", "https:",
        "https://a b", "/a\nb", "/\u{a0}", "blob:https://example.com/1",
    ];
    for bad in bad {
        assert_eq!(Link::new(bad), None, "{bad:?}");
    }
}

#[test]
fn a_link_is_set_changed_and_removed() {
    let mut editor = typed("see here now");
    select(&mut editor, (0, 4), (0, 8));
    editor.set_link(Link::new("/a"));
    select(&mut editor, (0, 4), (0, 6));
    editor.toggle_bold();
    // One link, though half of it is bold.
    assert_eq!(shown(&editor), "<p>see <a href=\"/a\"><strong>he</strong>re</a> now</p>");
    // Typing after it is not part of it, and typing inside is.
    caret(&mut editor, 0, 8);
    editor.insert("!");
    caret(&mut editor, 0, 4);
    editor.insert("*");
    caret(&mut editor, 0, 7);
    editor.insert("-");
    assert_eq!(plain(&shown(&editor)), "<p>see *<a href=\"/a\"><strong>he-</strong>re</a>! now</p>");
    // The caret inside is enough to change all of it.
    editor.set_link(Link::new("/b"));
    assert_eq!(editor.marks().link, Link::new("/b"));
    editor.set_link(None);
    assert_eq!(shown(&editor), "<p>see *<strong>he-</strong>re! now</p>");
    // Outside a link there is nothing to change.
    let before = editor.clone();
    editor.set_link(Link::new("/c"));
    assert_eq!(editor.document(), before.document());
}

#[test]
fn lines_become_headings_and_lists_and_paragraphs_again() {
    let mut editor = RichText::from_html("<p>a</p><p>b</p><p>c</p>");
    select(&mut editor, (0, 0), (1, 1));
    editor.set_kind(Kind::Numbered);
    assert_eq!(shown(&editor), "<ol><li>a</li><li>b</li></ol><p>c</p>");
    assert_eq!(editor.kind(), Some(Kind::Numbered));
    select(&mut editor, (1, 0), (2, 1));
    assert_eq!(editor.kind(), None);
    editor.set_kind(Kind::Bullet);
    assert_eq!(shown(&editor), "<ol><li>a</li></ol><ul><li>b</li><li>c</li></ul>");
    editor.set_kind(Kind::Bullet);
    assert_eq!(shown(&editor), "<ol><li>a</li></ol><p>b</p><p>c</p>");
    editor.set_kind(Kind::Heading3);
    assert_eq!(shown(&editor), "<ol><li>a</li></ol><h3>b</h3><h3>c</h3>");
}

#[test]
fn the_field_has_a_name_and_says_when_it_is_empty() {
    let mut editor = RichText::default();
    let empty = render_to_string(&editor.view("note", "Your note").unwrap());
    let field = "<div data-part=\"rich-text\" id=\"note\" role=\"textbox\" aria-multiline=\"true\" \
                 aria-label=\"Your note\" contenteditable=\"true\" data-state=";
    assert_eq!(plain(&empty), format!("{field}\"empty\"><p><br></p></div>"));
    editor.insert("a");
    let filled = render_to_string(&editor.view("note", "Your note").unwrap());
    assert_eq!(plain(&filled), format!("{field}\"filled\"><p>a</p></div>"));
}

#[test]
fn a_change_from_the_page_is_read_and_nothing_else_is() {
    let mut editor = RichText::default();
    let steps = [
        ("insert 0 0 0 0\none\ntwo", true, "<p>one</p><p>two</p>", "1 3 1 3"),
        ("back 1 3 1 3 1 2 1 3", true, "<p>one</p><p>tw</p>", "1 2 1 2"),
        ("delete 1 0 1 0 1 1 1 0", true, "<p>one</p><p>w</p>", "1 0 1 0"),
        ("select 0 3 0 1", false, "<p>one</p><p>w</p>", "0 3 0 1"),
        ("bold 0 3 0 1\n", true, "<p>o<strong>ne</strong></p><p>w</p>", "0 3 0 1"),
        ("italic 0 0 0 1", true, "<p><em>o</em><strong>ne</strong></p><p>w</p>", "0 0 0 1"),
        ("undo 0 0 0 1", true, "<p>o<strong>ne</strong></p><p>w</p>", "0 0 0 1"),
        ("split 0 1 0 1", true, "<p>o</p><p><strong>ne</strong></p><p>w</p>", "1 0 1 0"),
        ("undo 1 0 1 0", true, "<p>o<strong>ne</strong></p><p>w</p>", "0 1 0 1"),
        ("redo 0 1 0 1", true, "<p>o</p><p><strong>ne</strong></p><p>w</p>", "1 0 1 0"),
        ("paste 0 0 2 9\n<h1>T</h1>\n", true, "<h1>T</h1>", "0 1 0 1"),
    ];
    for (change, moves, want, selection) in steps {
        assert_eq!(editor.apply(change), moves, "{change}");
        assert_eq!((shown(&editor).as_str(), editor.selection_text().as_str()), (want, selection), "{change}");
    }
    let before = editor.clone();
    let wrong = [
        "", "\n", "insert", "insert 0 0\nx", "insert 0 0 0\nx", "insert 0 0 0 0 0 0\nx", "insert 0 0 0 -1\nx", "insert 0 0 0 a\nx",
        "insert  0 0 0 0\nx", "delete 0 0 0 1", "back 0 0 0 1 0 1 0 1 0 1", "drop 0 0 0 1", "insert 0 0 0 99999999999999999999\nx",
    ];
    for change in wrong {
        assert!(!editor.apply(change), "{change:?}");
        assert_eq!(editor, before, "{change:?}");
    }
}

#[test]
fn undo_goes_back_a_word_at_a_time_and_redo_forward() {
    let mut editor = typed("one two");
    assert!(editor.undo());
    assert_eq!(editor.document().text(), "one ");
    assert_eq!(editor.selection(), at(0, 4));
    assert!(editor.undo());
    assert!(editor.document().is_empty());
    assert!(!editor.undo());
    assert!(editor.redo() && editor.redo());
    assert_eq!(editor.document().text(), "one two");
    assert!(!editor.redo());
    // Erasing is one step, and typing after it another.
    for at in [6, 5, 4] {
        editor.delete_back(Place::new(0, at));
    }
    editor.insert("x");
    editor.undo();
    assert_eq!(editor.document().text(), "one ");
    editor.undo();
    assert_eq!(editor.document().text(), "one two");
    // Erasing somewhere else is another step.
    editor.delete(Place::new(0, 6), Place::new(0, 7));
    editor.delete(Place::new(0, 0), Place::new(0, 1));
    editor.undo();
    assert_eq!(editor.document().text(), "one tw");
    editor.undo();
    // What an input method puts in at once is a step of its own.
    editor.insert("日本");
    editor.insert("語");
    editor.undo();
    assert_eq!(editor.document().text(), "one two日本");
    editor.undo();
    assert_eq!(editor.document().text(), "one two");
    // A new change ends what redo could do.
    editor.insert("!");
    assert!(!editor.redo());
    // Moving the caret ends a step.
    caret(&mut editor, 0, 0);
    editor.insert("a");
    caret(&mut editor, 0, 0);
    editor.insert("b");
    editor.undo();
    assert_eq!(editor.document().text(), "aone two!");
}

#[test]
fn undo_brings_back_marks_and_the_selection_and_ignores_what_changed_nothing() {
    let mut editor = typed("word");
    select(&mut editor, (0, 4), (0, 0));
    editor.toggle_bold();
    editor.insert("");
    editor.insert("");
    editor.paste("<script>1</script>");
    editor.set_link(None);
    editor.undo();
    assert_eq!(shown(&editor), "<p><strong>word</strong></p>");
    assert_eq!(editor.selection(), (Place::new(0, 4), Place::new(0, 0)));
    editor.undo();
    assert_eq!(shown(&editor), "<p>word</p>");
}

#[test]
fn undo_keeps_a_limited_number_of_steps() {
    let mut editor = RichText::default();
    for _ in 0..UNDO_STEPS + 5 {
        editor.split();
    }
    let mut steps = 0;
    while editor.undo() {
        steps += 1;
    }
    assert_eq!((steps, editor.document().lines().len()), (UNDO_STEPS, 6));
}

#[test]
fn pasted_html_keeps_what_the_editor_knows() {
    let html = "<!DOCTYPE html><html><head><title>T</title><style>p{}</style></head><body>\n <!-- a > b -->
        <h1>One</h1> <h5 class=x>Five</h5>\n<div>a <b>b\n <I>c</I></b> &amp; d&#x21;&#33;<br/>e </div>
        <ul>\n<li>x<li><p>y</p>\n</ul><ol><li>z</ol><a href='/p?a=1&amp;b=2'>link</a></body></html>";
    assert_eq!(
        pasted(html),
        "<h1>One</h1><h3>Five</h3><p>a <strong>b </strong><strong><em>c</em></strong> &amp; d!!</p><p>e</p>\
         <ul><li>x</li><li>y</li></ul><ol><li>z</li></ol><p><a href=\"/p?a=1&amp;b=2\">link</a></p>"
    );
    // Marks written as styles, as other editors do.
    let html = "<b style='font-weight: normal'>a<span style=\"FONT-WEIGHT:700;font-style:Italic\">b</span></b>";
    assert_eq!(pasted(html), "<p>a<strong><em>b</em></strong></p>");
    assert_eq!(pasted("<pre>a  b\n\nc</pre>"), "<p>a  b</p><p><br></p><p>c</p>");
    assert_eq!(pasted("<table><tr><td>a</td><td>b</td></tr></table>"), "<p>a</p><p>b</p>");
}

#[test]
fn pasted_html_goes_where_the_caret_is() {
    let mut editor = typed("start end");
    caret(&mut editor, 0, 6);
    editor.paste("<b>x</b>");
    assert_eq!(shown(&editor), "<p>start <strong>x</strong>end</p>");
    editor.undo();
    editor.paste("<p>x</p><ul><li>y</li></ul>");
    assert_eq!(shown(&editor), "<p>start x</p><ul><li>yend</li></ul>");
    assert_eq!(editor.selection(), at(1, 1));
    // An empty line takes the kind of what is pasted into it.
    let mut editor = RichText::default();
    editor.paste("<h1>T</h1>");
    assert_eq!(shown(&editor), "<h1>T</h1>");
}

#[test]
fn hostile_html_leaves_only_text() {
    let cases = [
        ("a<script>alert(1)</script>b", "<p>ab</p>"),
        ("a<ScRiPt x='>'>alert('</p>')</ sCrIpT></script\n>b", "<p>ab</p>"),
        ("a<script></</script>b", "<p>ab</p>"),
        ("a<script></scripty></script/>b", "<p>ab</p>"),
        ("a<script>never closed", "<p>a</p>"),
        ("<img src=x onerror=alert(1)>a", "<p>a</p>"),
        ("<p onclick=alert(1) style='background:url(//e)' id=x>a</p>", "<p>a</p>"),
        ("<svg><a href='/x'>t</a><script>1</script></svg>a", "<p>a</p>"),
        ("<svg/onload=alert(1)>", ""),
        ("<iframe srcdoc='<script>1</script>'><b>x</b></iframe>a", "<p>a</p>"),
        ("<template><b>x</b></template><noscript><p title='</noscript><img onerror=1>'>", ""),
        ("<a href='javascript:alert(1)'>a</a>", "<p>a</p>"),
        ("<a href='java&#9;script&#58;alert(1)'>a</a>", "<p>a</p>"),
        ("<a href=/ok href='javascript:1'>a</a>", "<p><a href=\"/ok\">a</a></p>"),
        ("<a href='/\"onclick=\"x'>a</a>", "<p><a href=\"/&quot;onclick=&quot;x\">a</a></p>"),
        ("&lt;script&gt;alert(1)&lt;/script&gt;", "<p>&lt;script&gt;alert(1)&lt;/script&gt;</p>"),
        ("<<b>a", "<p>&lt;<strong>a</strong></p>"),
        ("1 < 2 & 3 &bogus; &#xD800; &#0;", "<p>1 &lt; 2 &amp; 3 &amp;bogus; &amp;#xD800; </p>"),
        ("<!-->a<!--->b<!-- <b>c", "<p>ab</p>"),
        ("<p hidden>a</p><p style='display:none'>b</p>c", "<p>c</p>"),
        ("a<b", "<p>a</p>"),
        ("a<a href='x", "<p>a</p>"),
        ("a</", "<p>a</p>"),
        ("<b =x= =>a</b>", "<p><strong>a</strong></p>"),
    ];
    for (html, want) in cases {
        let want = if want.is_empty() { "<p><br></p>" } else { want };
        assert_eq!(pasted(html), want, "{html}");
    }
}

#[test]
fn a_large_or_deep_paste_is_read_in_a_moment() {
    let long = "/x".repeat(100_000);
    let inputs = [
        "<b>".repeat(200_000) + "x",
        "<ul><li>".repeat(100_000) + "x",
        "</b>".repeat(200_000) + "x",
        "<".repeat(400_000) + " x",
        "&".repeat(400_000) + "x",
        "<script>".to_owned() + &"</".repeat(300_000) + "</script>x",
        "<b x='".repeat(100_000) + "'>x",
        "<!--".repeat(100_000) + "-->x",
        "<b ".to_owned() + &"=".repeat(400_000) + ">x",
        format!("<a href='{long}'>") + &"<i>a</i>b".repeat(20_000) + "x",
    ];
    for html in inputs {
        let start = Instant::now();
        let document = RichText::from_html(&html);
        assert!(document.document().text().ends_with('x'), "{}", &html[..20]);
        assert!(start.elapsed() < Duration::from_secs(5), "{} took {:?}", &html[..20], start.elapsed());
    }
}

/// Any changes in any order leave a document that keeps its rules, that is
/// read back from its own HTML as it was, and that undo and redo restore.
#[test]
fn any_changes_can_be_saved_undone_and_made_again() {
    const TEXTS: [&str; 8] = ["a", " ", "  b ", "<i>&amp;", "\"'\t", "é🙂", "x\ny", "\u{a0}"];
    const PASTES: [&str; 5] =
        ["<h2>t</h2>", "<ul><li>a<li>b</ul>", "<b> a <i>b</i></b>", "<a href='/a&amp;b'>l</a>", "<p><br></p><p>z</p>"];
    const KINDS: [Kind; 6] =
        [Kind::Paragraph, Kind::Heading1, Kind::Heading2, Kind::Heading3, Kind::Bullet, Kind::Numbered];
    for seed in 1..300u64 {
        let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15);
        let mut next = |below: usize| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state % below as u64) as usize
        };
        let mut editor = RichText::default();
        for step in 0..80 {
            let place = Place::new(next(5), next(8));
            match next(12) {
                0..3 => editor.insert(TEXTS[next(8)]),
                3 => editor.paste(PASTES[next(5)]),
                4 => editor.split(),
                5 => editor.delete(place, Place::new(place.line, next(8))),
                6 => editor.delete_back(place),
                7 => editor.select(place, place),
                8 => editor.select(place, Place::new(next(5), next(8))),
                9 => [RichText::toggle_bold, RichText::toggle_italic][next(2)](&mut editor),
                10 => editor.set_kind(KINDS[next(6)]),
                _ => editor.set_link([None, Link::new("/x"), Link::new("https://example.com/?a&b")][next(3)].clone()),
            }
            let document = editor.document();
            let (anchor, head) = editor.selection();
            for place in [anchor, head] {
                let line = document.lines().nth(place.line).expect("the caret is on a line");
                assert!(place.offset <= line.len(), "seed {seed} step {step}");
            }
            for line in document.lines() {
                assert!(line.runs().iter().all(|run| !run.text().is_empty()), "seed {seed} step {step}");
                assert!(line.runs().windows(2).all(|two| two[0].marks() != two[1].marks()), "seed {seed} step {step}");
            }
            assert_eq!(RichText::from_html(&saved(document)).document(), document, "seed {seed} step {step}");
        }
        let last = editor.document().clone();
        let mut steps = 0;
        while editor.undo() {
            steps += 1;
        }
        assert!(steps < UNDO_STEPS && editor.document().is_empty(), "seed {seed}");
        while editor.redo() {}
        assert_eq!(*editor.document(), last, "seed {seed}");
    }
}
