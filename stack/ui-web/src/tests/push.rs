use crate::push::{Update, current, subscribe, subscribe_snippet, unsubscribe};
use crate::script::{ScriptError, in_page_event, take};

#[test]
fn no_server_key_can_add_code() {
    let hostile = "\"; alert(1); (\"\n</script>\u{2028}`${x}`\\";
    let code = subscribe_snippet(hostile);
    let line = code.lines().next().unwrap().strip_prefix("const text = ").unwrap().strip_suffix(';').unwrap();
    assert_eq!(json::decode(line), Ok(json::Value::String(hostile.into())), "{line}");
}

#[test]
fn each_answer_reads_as_one_update() {
    for (detail, update) in [
        (r#"{"result":{"subscribed":"{}"}}"#, Update::Subscribed("{}".into())),
        (r#"{"result":{"unsubscribed":"https://a.example"}}"#, Update::Unsubscribed(Some("https://a.example".into()))),
        (r#"{"result":"none"}"#, Update::Unsubscribed(None)),
        (r#"{"result":"denied"}"#, Update::Denied),
        (r#"{"result":"dismissed"}"#, Update::Dismissed),
        (r#"{"result":"no worker"}"#, Update::NoWorker),
        (r#"{"result":"unsupported"}"#, Update::Unsupported),
        (r#"{"error":"why"}"#, Update::Failed("why".into())),
    ] {
        assert_eq!(Update::read(detail), Some(update), "{detail}");
    }
    for other in [
        "",
        r#"{"message":"denied"}"#,
        r#"{"result":"granted"}"#,
        r#"{"result":{"subscribed":1}}"#,
        r#"{"result":{"unsubscribed":null}}"#,
        r#"{"result":null}"#,
    ] {
        assert_eq!(Update::read(other), None, "{other:?}");
    }
}

#[test]
fn only_subscribe_asks_the_person() {
    let sent = |ask: &dyn Fn() -> Result<(), ScriptError>| {
        assert_eq!(in_page_event(ask), Ok(()));
        take().concat()
    };
    let asks = |code: &str| (code.contains("requestPermission"), code.contains(".subscribe("), code.contains(".unsubscribe()"));
    assert_eq!(asks(&sent(&|| subscribe("push", "BA"))), (true, true, true));
    assert_eq!(asks(&sent(&|| unsubscribe("push"))), (false, false, true));
    assert_eq!(asks(&sent(&|| current("push"))), (false, false, false));
}

#[test]
fn only_a_browser_has_push_messages() {
    assert_eq!(subscribe("push", "BA"), Err(ScriptError::NoPage));
    assert_eq!(unsubscribe("push"), Err(ScriptError::NoPage));
    assert_eq!(current("push"), Err(ScriptError::NoPage));
}
