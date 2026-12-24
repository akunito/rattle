use crate::events::{Control, Event};
use crate::forms::{Errors, Form, Input, Value, Values};
use crate::runtime::{App, Outbox, Runtime};
use ui::diff::apply;
use ui::element::Element;
use ui::render::render_to_string;

struct Ticket {
    form: Form<'static>,
    sent: Vec<Values>,
}

impl Ticket {
    fn open() -> Runtime<Self> {
        let form = Form::new(
            "ticket",
            [
                ("name", "Name", Input::Text("")),
                ("reply", "Reply", Input::Checkbox(false)),
                (
                    "size",
                    "Size",
                    Input::Radio("s", &[("s", "Small"), ("l", "Large")]),
                ),
                (
                    "color",
                    "Color",
                    Input::Select("red", &[("red", "Red"), ("blue", "Blue")]),
                ),
                ("note", "Details", Input::Textarea("")),
            ],
        )
        .unwrap()
        .validate_with(
            |name, value| match (name, value) {
                ("name", Value::Text(s)) if s.is_empty() => Some("Enter <name>".into()),
                _ => None,
            },
            |values| {
                let mut errors = Errors::new();
                if values["reply"] == Value::Checked(true)
                    && values["note"] == Value::Text(String::new())
                {
                    errors.insert("note".into(), "Add a question".into());
                }
                errors
            },
        );
        Runtime::new(Self {
            form,
            sent: Vec::new(),
        })
    }
}

impl App for Ticket {
    type State = Self;
    type Msg = ();
    fn message(_: &str) -> Option<()> {
        None
    }
    fn update(_: &mut Self, _: (), _: &mut Outbox<()>) {}
    fn view(state: &Self) -> Element {
        Element::node(state.form.node().unwrap())
    }
    fn on_event(
        state: &mut Self,
        name: &str,
        event: Event<'_>,
        control: &mut Control,
        _: &mut Outbox<()>,
    ) {
        if let Some(values) = state.form.handle(name, event, control) {
            state.sent.push(values);
        }
    }
}

fn dispatch(page: &mut Runtime<Ticket>, path: &[usize], event: Event<'_>) {
    let mut screen = page.shown().clone();
    let result = page.event_at(path, event);
    assert_eq!(result.control.default_prevented(), event == Event::Submit);
    apply(&mut screen, &result.patches.unwrap()).unwrap();
    assert_eq!(&screen, page.shown());
}

#[test]
fn editing_then_submitting_collects_all_five_controls_by_name() {
    let mut page = Ticket::open();
    for (path, value) in [
        (&[0, 0, 1][..], "Zoë & 李"),
        (&[1, 0, 1], "true"),
        (&[2, 2, 0], "l"),
        (&[3, 0, 1], "blue"),
        (&[4, 0, 1], "Line 1\nLine 2"),
    ] {
        dispatch(&mut page, path, Event::Input { value });
    }
    assert!(page.state().sent.is_empty());
    dispatch(&mut page, &[], Event::Submit);
    dispatch(&mut page, &[1, 0, 1], Event::Input { value: "false" });
    dispatch(&mut page, &[], Event::Submit);
    let mut values = Values::from([
        ("name".into(), Value::Text("Zoë & 李".into())),
        ("reply".into(), Value::Checked(true)),
        ("size".into(), Value::Text("l".into())),
        ("color".into(), Value::Text("blue".into())),
        ("note".into(), Value::Text("Line 1\nLine 2".into())),
    ]);
    assert_eq!(page.state().sent[0], values);
    values.insert("reply".into(), Value::Checked(false));
    assert_eq!(page.state().sent[1], values);
}

#[test]
fn invalid_submit_shows_field_and_cross_field_errors_without_sending() {
    let mut page = Ticket::open();
    dispatch(&mut page, &[1, 0, 1], Event::Input { value: "true" });
    dispatch(&mut page, &[], Event::Submit);
    let html = render_to_string(page.shown());
    assert!(html.contains(r#"aria-describedby="ticket:error:0""#));
    assert!(html.contains(
        r#"</label><span role="alert" id="ticket:error:0">Enter &lt;name&gt;</span></div>"#
    ));
    assert!(html.contains(r#"id="ticket:error:4">Add a question</span></div>"#));
    assert!(page.state().sent.is_empty());
    dispatch(&mut page, &[0, 0, 1], Event::Input { value: "Li" });
    assert!(!render_to_string(page.shown()).contains("ticket:error:0"));
    dispatch(&mut page, &[], Event::Submit);
    assert!(page.state().sent.is_empty());
    dispatch(&mut page, &[1, 0, 1], Event::Input { value: "false" });
    assert!(!render_to_string(page.shown()).contains("aria-invalid"));
    dispatch(&mut page, &[], Event::Submit);
    assert_eq!(page.state().sent.len(), 1);
}

#[test]
fn typed_edits_wake_only_their_readers_and_stay_in_one_form() {
    let mut form = Form::new(
        "a",
        [
            ("terms", "Terms", Input::Checkbox(false)),
            (
                "size",
                "Size",
                Input::Select("s", &[("s", "Small"), ("l", "Large")]),
            ),
        ],
    )
    .unwrap();
    form.read("terms", 1);
    form.read("size", 2);
    let mut control = Control::default();
    form.handle(
        "another:terms",
        Event::Input { value: "true" },
        &mut control,
    );
    form.handle("another", Event::Submit, &mut control);
    assert!(!control.default_prevented());
    assert!(!form.set("terms", Value::Text("true".into())));
    assert!(!form.set("size", Value::Text("xl".into())));
    assert!(form.set("terms", Value::Checked(false)));
    assert!(form.take_woken().is_empty());
    assert!(form.set("terms", Value::Checked(true)));
    assert_eq!(form.take_woken(), [1]);
    assert_eq!(form.get("terms"), Some(&Value::Checked(true)));
    form.unsubscribe(2);
    assert!(form.set("size", Value::Text("l".into())));
    assert!(form.take_woken().is_empty());
}

#[test]
fn ambiguous_names_and_choices_are_refused() {
    let field = ("name", "Name", Input::Text(""));
    assert!(Form::new("f", [field, field]).is_err());
    for id in ["", "ticket:error:0", "two words"] {
        assert!(Form::new(id, [field]).is_err());
    }
    let duplicate = Input::Radio("a", &[("a", "One"), ("a", "Two")]);
    assert!(Form::new("f", [("level", "Level", duplicate)]).is_err());
    assert!(Form::new("f", [("region", "Region", Input::Select("us", &[]))]).is_err());
}

#[test]
fn a_form_error_can_require_an_initially_empty_radio_group() {
    let mut form = Form::new(
        "size",
        [("pick", "Pick", Input::Radio("", &[("m", "Medium")]))],
    )
    .unwrap()
    .validate_with(
        |_, _| None,
        |values| {
            let mut errors = Errors::new();
            if values["pick"] == Value::Text(String::new()) {
                errors.insert(String::new(), "Choose a size".into());
            }
            errors
        },
    );
    let mut control = Control::default();
    assert!(form.handle("size", Event::Submit, &mut control).is_none());
    let html = render_to_string(&Element::node(form.node().unwrap()));
    assert!(html.contains(r#"<p role="alert">Choose a size</p>"#));
    assert!(!html.contains("checked"));
    assert!(form.set("pick", Value::Text("m".into())));
    assert!(form.handle("size", Event::Submit, &mut control).is_some());
}

#[test]
fn an_empty_value_is_reserved_for_an_unselected_radio_group() {
    let choices = &[("", "Empty"), ("m", "Medium")];
    for initial in ["", "m"] {
        assert!(
            matches!(
                Form::new("f", [("pick", "Pick", Input::Radio(initial, choices))]),
                Err("pick")
            ),
            "an empty radio choice would collide with no selection"
        );
    }

    let mut form = Form::new("f", [("pick", "Pick", Input::Select("", choices))]).unwrap();
    assert!(form.set("pick", Value::Text("m".into())));
    assert!(form.set("pick", Value::Text(String::new())));
    assert_eq!(form.get("pick"), Some(&Value::Text(String::new())));
}

#[test]
fn a_form_is_drawn_with_the_value_of_each_control() {
    let mut form = Form::new(
        "f",
        [
            ("name", "Name", Input::Text("a\"b")),
            ("reply", "Reply", Input::Checkbox(true)),
            ("size", "Size", Input::Radio("l", &[("s", "Small"), ("l", "Large")])),
            ("color", "Color", Input::Select("red", &[("red", "Red"), ("blue", "Blue")])),
            ("note", "Note", Input::Textarea("one\ntwo")),
        ],
    )
    .unwrap();
    let control = |name: &str| format!(r#"name="{name}" data-ui-field="" data-on-input="f:{name}""#);
    let html = |form: &Form<'_>| render_to_string(&Element::node(form.node().unwrap()));
    let drawn = html(&form);
    assert!(drawn.starts_with(r#"<form id="f" novalidate="" data-on-submit="f"><div><label>Name<input "#), "{drawn}");
    assert!(drawn.contains(&format!(r#"<input {} value="a&quot;b">"#, control("name"))), "{drawn}");
    assert!(drawn.contains(&format!(r#"<label>Reply<input {} type="checkbox" checked=""></label>"#, control("reply"))), "{drawn}");
    let size = control("size");
    assert!(
        drawn.contains(&format!(
            r#"<fieldset><legend>Size</legend><label><input {size} type="radio" value="s">Small</label><label><input {size} type="radio" value="l" checked="">Large</label></fieldset>"#
        )),
        "{drawn}"
    );
    assert!(
        drawn.contains(&format!(
            r#"<select {}><option value="red" selected="">Red</option><option value="blue">Blue</option></select>"#,
            control("color")
        )),
        "{drawn}"
    );
    assert!(drawn.contains(&format!("<textarea {}>one\ntwo</textarea>", control("note"))), "{drawn}");
    let keys: Vec<Option<String>> = form.node().unwrap().children().iter().map(|row| match row {
        Element::Node(node) => node.key_of().map(str::to_owned),
        Element::Text(_) => None,
    }).collect();
    assert_eq!(keys, ["name", "reply", "size", "color", "note"].map(|name| Some(name.to_owned())));

    assert!(form.set("reply", Value::Checked(false)));
    assert!(form.set("size", Value::Text(String::new())));
    let drawn = html(&form);
    assert!(!drawn.contains("checked"), "{drawn}");
}

#[test]
fn a_control_refuses_a_value_it_cannot_hold() {
    let options: &[(&str, &str)] = &[("m", "Medium")];
    let mut form = Form::new(
        "f",
        [
            ("line", "Line", Input::Text("a")),
            ("area", "Area", Input::Textarea("b")),
            ("check", "Check", Input::Checkbox(true)),
            ("pick", "Pick", Input::Radio("m", options)),
            ("list", "List", Input::Select("m", options)),
        ],
    )
    .unwrap();
    let text = |text: &str| Value::Text(text.into());
    for (name, value) in [
        ("line", text("a\nb")),
        ("line", text("a\rb")),
        ("line", Value::Checked(true)),
        ("area", text("a\r\nb")),
        ("area", Value::Checked(true)),
        ("check", text("")),
        ("pick", text("x")),
        ("pick", Value::Checked(true)),
        ("list", text("")),
        ("nobody", text("a")),
    ] {
        let before = form.get(name).cloned();
        assert!(!form.set(name, value.clone()), "{name} {value:?}");
        assert_eq!(form.get(name).cloned(), before, "{name} {value:?}");
    }
    assert!(form.set("area", text("a\nb")));
    assert!(form.set("pick", text("")));

    // Neither does the event of a listener that is not the form's own.
    let mut control = Control::default();
    for (listener, value) in [("f:check", "yes"), ("f:check", ""), ("fcheck", "false"), ("f", "false"), ("check", "false")] {
        assert_eq!(form.handle(listener, Event::Input { value }, &mut control), None);
        assert_eq!(form.get("check"), Some(&Value::Checked(true)), "{listener} {value}");
    }
    assert_eq!(form.handle("f:line", Event::Submit, &mut control), None);
    assert!(!control.default_prevented());

    for input in [Input::Text("a\nb"), Input::Textarea("a\r"), Input::Radio("", &[]), Input::Radio("x", options)] {
        assert_eq!(Form::new("f", [("name", "Name", input)]).err(), Some("name"));
    }
    assert_eq!(Form::new("f", [("", "Name", Input::Text(""))]).err(), Some(""));
    assert_eq!(Form::new("a b", []).err(), Some("a b"));
}

#[test]
fn the_error_of_a_field_is_shown_before_the_form_s_error_for_it() {
    let mut form = Form::new("f", [("a", "A", Input::Text("")), ("b", "B", Input::Text(""))]).unwrap().validate_with(
        |name, _| (name == "a").then(|| "of the field".to_owned()),
        |_| ["a", "b"].map(|name| (name.to_owned(), format!("of the form {name}"))).into(),
    );
    assert_eq!(form.handle("f", Event::Submit, &mut Control::default()), None);
    let html = render_to_string(&Element::node(form.node().unwrap()));
    assert!(html.contains(r#"id="f:error:0">of the field</span>"#), "{html}");
    assert!(html.contains(r#"id="f:error:1">of the form b</span>"#), "{html}");
    assert!(!html.contains("of the form a") && !html.contains("<p "), "{html}");
}
