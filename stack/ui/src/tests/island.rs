use crate::element::{BuildError, Element, Node};
use crate::island::Island;
use crate::markup;
use crate::render::render_to_string;

fn clock(source: &str) -> Result<Island, BuildError> {
    Ok(Island { source: source.into(), state: r#"["clock",7]"#.into(), view: markup!(b { "7" })? })
}

#[test]
fn an_island_keeps_its_tag_and_carries_its_file_and_state() {
    let page = markup!(main {
        p { "Plain" }
        aside { class: "box", island: clock("page.wasm"), id: "now" }
    });
    assert_eq!(
        render_to_string(&page.unwrap()),
        "<main><p>Plain</p><aside class=\"box\" id=\"now\" data-ui-island=\"page.wasm\" \
         data-ui-state=\"[&quot;clock&quot;,7]\"><b>7</b></aside></main>"
    );
}

#[test]
fn a_tag_with_an_island_has_nothing_else_inside() {
    let refused = Err(BuildError::BadIsland("a.wasm".into()));
    assert_eq!(markup!(div { island: clock("a.wasm"), "text" }), refused);
    assert_eq!(markup!(div { island: clock("a.wasm"), b { "one" } { "" } }), refused);
    assert_eq!(markup!(div { island: clock("b.wasm"), island: clock("a.wasm") }), refused);
    let host = Node::new("div").unwrap().child(Element::text("")).unwrap();
    assert_eq!(clock("a.wasm").unwrap().on(host).map(Element::node), refused);
}

#[test]
fn an_island_that_cannot_be_built_fails_the_page_with_its_error() {
    let failed = || Err(BuildError::BadTag("<b>".into()));
    assert_eq!(markup!(div { island: failed() }), Err(BuildError::BadTag("<b>".into())));
    // The first error is the one that is told.
    let two = markup!(div { island: failed(), island: Err(BuildError::BadTag("2".into())) });
    assert_eq!(two, Err(BuildError::BadTag("<b>".into())));
    assert_eq!(markup!(br { island: clock("a.wasm") }), Err(BuildError::ChildOfVoid("br".into())));
    let twice = markup!(div { "data-ui-state": "mine", island: clock("a.wasm") });
    assert_eq!(twice, Err(BuildError::DuplicateAttribute("data-ui-state".into())));
}
