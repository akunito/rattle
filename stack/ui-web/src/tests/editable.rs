use crate::editable::{listen, read, select};
use crate::script::ScriptError;

#[test]
fn a_change_is_passed_on_as_it_came() {
    assert_eq!(read(r#"{"message":"insert 0 0 0 0\n\"é\""}"#).as_deref(), Some("insert 0 0 0 0\n\"é\""));
    for detail in ["", "insert", r#"{"result":"undo"}"#, r#"{"error":"undo"}"#, r#"{"message":1}"#] {
        assert_eq!(read(detail), None, "{detail}");
    }
}

#[test]
fn only_a_browser_edits() {
    assert_eq!(listen("edit", "note"), Err(ScriptError::NoPage));
    assert_eq!(select("edit", "0 0 0 0"), Err(ScriptError::NoPage));
}
