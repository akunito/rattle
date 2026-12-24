//! Utility classes: exactly the rules a page uses, variants, live updates.

use crate::element::{Element, Node};
use crate::utility::{attach, rule, sheet, Live};

fn page(classes: &[&str]) -> Element {
    let kids = classes.iter().map(|c| Element::node(Node::new("p").unwrap().attr("class", c).unwrap()));
    Element::node(Node::new("div").unwrap().with_children(kids).unwrap())
}

#[test]
fn a_page_with_three_utilities_gets_exactly_their_rules() {
    let built = sheet(&page(&["p-4 card", "flex", "text-red p-4"]));
    assert_eq!(built, ".flex { display: flex; } .p-4 { padding: 1rem; } .text-red { color: #dc2626; }");
    assert_eq!(sheet(&page(&["card title"])), "");
}

#[test]
fn a_variant_reaches_only_its_state_or_width() {
    assert_eq!(rule("hover:bg-blue").unwrap(), ".hover\\:bg-blue:hover { background-color: #2563eb; }");
    assert_eq!(rule("md:px-2").unwrap(), "@media (min-width: 768px) { .md\\:px-2 { padding-left: 0.5rem; padding-right: 0.5rem; } }");
    assert_eq!(rule("m-0").unwrap(), ".m-0 { margin: 0; }");
    assert_eq!(rule("text-2xl").unwrap(), ".text-2xl { font-size: 1.5rem; }");
    assert_eq!(rule("hover:hover:p-1"), None);
    assert_eq!(rule("p-x"), None);
    assert_eq!(rule("wide:p-1"), None);
    assert_eq!(sheet(&page(&["md:flex block"])), ".block { display: block; } @media (min-width: 768px) { .md\\:flex { display: flex; } }");
}

#[test]
fn responsive_rules_follow_breakpoint_order() {
    let html = page(&["lg:hidden sm:flex block", "md:grid"]);
    assert_eq!(
        sheet(&html),
        concat!(
            ".block { display: block; } ",
            "@media (min-width: 640px) { .sm\\:flex { display: flex; } } ",
            "@media (min-width: 768px) { .md\\:grid { display: grid; } } ",
            "@media (min-width: 1024px) { .lg\\:hidden { display: none; } }",
        ),
    );

    let html = page(&["hover:lg:bg-green hover:sm:bg-blue sm:hover:bg-red"]);
    assert_eq!(
        sheet(&html),
        concat!(
            "@media (min-width: 640px) { .hover\\:sm\\:bg-blue:hover { background-color: #2563eb; } } ",
            "@media (min-width: 640px) { .sm\\:hover\\:bg-red:hover { background-color: #dc2626; } } ",
            "@media (min-width: 1024px) { .hover\\:lg\\:bg-green:hover { background-color: #16a34a; } }",
        ),
    );
}

#[test]
fn adding_a_class_gives_a_new_sheet_and_nothing_new_gives_none() {
    let mut live = Live::new();
    assert_eq!(live.update(&page(&["flex"])).as_deref(), Some(".flex { display: flex; }"));
    assert_eq!(live.update(&page(&["flex card"])), None);
    assert_eq!(live.update(&page(&["flex", "gap-2"])).as_deref(), Some(".flex { display: flex; } .gap-2 { gap: 0.5rem; }"));
    assert_eq!(live.update(&page(&[])), None);
}

#[test]
fn every_utility_has_its_own_rule() {
    for (class, declarations) in [
        ("p-4", "padding: 1rem;"),
        ("px-4", "padding-left: 1rem; padding-right: 1rem;"),
        ("py-4", "padding-top: 1rem; padding-bottom: 1rem;"),
        ("pt-4", "padding-top: 1rem;"),
        ("pb-4", "padding-bottom: 1rem;"),
        ("pl-4", "padding-left: 1rem;"),
        ("pr-4", "padding-right: 1rem;"),
        ("m-4", "margin: 1rem;"),
        ("mx-4", "margin-left: 1rem; margin-right: 1rem;"),
        ("my-4", "margin-top: 1rem; margin-bottom: 1rem;"),
        ("mt-4", "margin-top: 1rem;"),
        ("mb-4", "margin-bottom: 1rem;"),
        ("ml-4", "margin-left: 1rem;"),
        ("mr-4", "margin-right: 1rem;"),
        ("gap-4", "gap: 1rem;"),
        ("w-4", "width: 1rem;"),
        ("h-4", "height: 1rem;"),
        ("w-full", "width: 100%;"),
        ("h-full", "height: 100%;"),
        ("m-auto", "margin: auto;"),
        ("mx-auto", "margin-left: auto; margin-right: auto;"),
        ("block", "display: block;"),
        ("inline-block", "display: inline-block;"),
        ("flex", "display: flex;"),
        ("grid", "display: grid;"),
        ("hidden", "display: none;"),
        ("flex-col", "flex-direction: column;"),
        ("flex-wrap", "flex-wrap: wrap;"),
        ("items-start", "align-items: flex-start;"),
        ("items-center", "align-items: center;"),
        ("items-end", "align-items: flex-end;"),
        ("justify-start", "justify-content: flex-start;"),
        ("justify-center", "justify-content: center;"),
        ("justify-end", "justify-content: flex-end;"),
        ("justify-between", "justify-content: space-between;"),
        ("font-bold", "font-weight: 700;"),
        ("font-normal", "font-weight: 400;"),
        ("text-left", "text-align: left;"),
        ("text-center", "text-align: center;"),
        ("text-right", "text-align: right;"),
        ("border", "border: 1px solid;"),
        ("rounded", "border-radius: 0.25rem;"),
        ("rounded-lg", "border-radius: 0.5rem;"),
        ("rounded-full", "border-radius: 9999px;"),
        ("text-xs", "font-size: 0.75rem;"),
        ("text-sm", "font-size: 0.875rem;"),
        ("text-base", "font-size: 1rem;"),
        ("text-lg", "font-size: 1.125rem;"),
        ("text-xl", "font-size: 1.25rem;"),
        ("text-2xl", "font-size: 1.5rem;"),
        ("text-3xl", "font-size: 1.875rem;"),
    ] {
        assert_eq!(rule(class), Some(format!(".{class} {{ {declarations} }}")));
    }
    for (name, hex) in [
        ("black", "#000"),
        ("white", "#fff"),
        ("gray", "#6b7280"),
        ("red", "#dc2626"),
        ("green", "#16a34a"),
        ("blue", "#2563eb"),
        ("yellow", "#ca8a04"),
        ("orange", "#ea580c"),
    ] {
        assert_eq!(rule(&format!("text-{name}")), Some(format!(".text-{name} {{ color: {hex}; }}")));
        assert_eq!(rule(&format!("bg-{name}")), Some(format!(".bg-{name} {{ background-color: {hex}; }}")));
    }
}

#[test]
fn a_class_that_only_looks_like_a_utility_is_the_pages_own() {
    // A step is one to three digits, each step a quarter of a rem.
    assert_eq!(rule("p-10").unwrap(), ".p-10 { padding: 2.5rem; }");
    assert_eq!(rule("w-999").unwrap(), ".w-999 { width: 249.75rem; }");
    let own = [
        "", "p", "p-", "p-+1", "p--1", "p-1000", "p-1.5", "gap-full", "my-auto", "text-", "text-pink", "bg-lg",
        "border-red", "rounded-4", "flex-row", "hover:", "hover:card", "sm:md:p-1", "hover:focus:p-1",
        "active:p-1", "p-1:hover",
    ];
    for class in own {
        assert_eq!(rule(class), None, "{class:?}");
    }
}

#[test]
fn a_focus_rule_waits_for_the_focus() {
    assert_eq!(rule("focus:p-1").unwrap(), ".focus\\:p-1:focus { padding: 0.25rem; }");
    let both = "@media (min-width: 1024px) { .lg\\:focus\\:p-1:focus { padding: 0.25rem; } }";
    assert_eq!(rule("lg:focus:p-1").unwrap(), both);
}

#[test]
fn only_class_attributes_name_classes_and_any_white_space_parts_them() {
    let node = Node::new("p").unwrap().attr("id", "flex").unwrap().attr("title", "grid").unwrap();
    let node = node.attr("class", "m-0\tblock\n p-0").unwrap();
    let tree = Element::node(node.child(page(&["gap-0"])).unwrap());
    let css = ".block { display: block; } .gap-0 { gap: 0; } .m-0 { margin: 0; } .p-0 { padding: 0; }";
    assert_eq!(sheet(&tree), css);
    assert_eq!(attach(&tree), crate::head::style(css));
}

#[test]
fn a_utility_that_left_the_page_stays_in_the_live_sheet() {
    let mut live = Live::new();
    live.update(&page(&["flex"]));
    assert_eq!(live.update(&page(&["m-0"])).as_deref(), Some(".flex { display: flex; } .m-0 { margin: 0; }"));
    assert_eq!(live.update(&page(&["flex"])), None);
}
