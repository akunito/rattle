//! CSS modules: per-module names, the sheet and refused values.

use crate::css_module::{class_name, sheet};
use crate::style::StyleError;

mod header {
    crate::css_module! {
        pub mod styles {
            title { "font-size": "2em" }
            sub_title { "color": "gray", "margin": "0" }
        }
    }
}

mod footer {
    crate::css_module! {
        pub mod styles {
            title { "font-size": "1em" }
        }
    }
}

crate::css_module! {
    pub mod r#type {
        r#match { "color": "blue" }
    }
}

#[test]
fn raw_keywords_make_plain_css_class_names() {
    let name = r#type::r#match();
    assert!(name.starts_with("type-match-") && !name.contains('#'), "{name}");
}

#[test]
fn two_modules_defining_title_get_different_classes() {
    let (a, b) = (header::styles::title(), footer::styles::title());
    assert_ne!(a, b);
    assert!(a.starts_with("styles-title-") && b.starts_with("styles-title-"), "{a} {b}");
    // The same module gives the same name every time.
    assert_eq!(a, header::styles::title());
    assert_eq!(header::styles::sub_title(), class_name(&format!("{}::header::styles", module_path!()), "sub_title"));
    assert!(header::styles::sub_title().starts_with("styles-sub-title-"));
}

#[test]
fn the_sheet_styles_exactly_the_names_the_classes_return() {
    let css = header::styles::sheet().unwrap();
    assert_eq!(
        css,
        format!(".{} {{ font-size: 2em; }} .{} {{ color: gray; margin: 0; }}", header::styles::title(), header::styles::sub_title())
    );
    assert_eq!(footer::styles::sheet().unwrap(), format!(".{} {{ font-size: 1em; }}", footer::styles::title()));
    assert_eq!(r#type::sheet().unwrap(), format!(".{} {{ color: blue; }}", r#type::r#match()));
    assert_eq!(header::styles::attach().unwrap(), crate::head::style(&css));
}

#[test]
fn a_module_value_that_could_break_out_is_refused() {
    assert_eq!(sheet("m", &[("t", &[("color", "red} p {")])]), Err(StyleError::BadValue("red} p {".to_string())));
    assert_eq!(sheet("m", &[("t", &[("co lor", "red")])]), Err(StyleError::BadProperty("co lor".to_string())));
    assert_eq!(sheet("m", &[]), Ok(String::new()));
}

#[test]
fn a_class_name_holds_the_module_the_class_and_the_hash_of_the_whole_path() {
    // FNV-1a over the whole path, always eight digits: names in stored pages
    // and sheets must not change from one build to the next.
    assert_eq!(class_name("app::my_card", "sub_title"), "my-card-sub-title-af5871d1");
    assert_eq!(class_name("card", "title"), "card-title-8827595f");
    assert_eq!(class_name("app::m100", "t"), "m100-t-0f1b3b5a");
    assert_eq!(class_name("app::r#type", "r#match"), "type-match-02ed55cf");
}
