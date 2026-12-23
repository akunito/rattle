// A note with a toolbar. The browser test (stack/ui-primitives/
// test_rich_text.py) types, pastes and undoes in it, and reads #saved, which
// shows the HTML that an app would keep, and #at, where the caret is.

use ui::element::{Element, Node};
use ui::render::render_to_string;
use ui_primitives::rich_text::{Kind, Link, RichText};
use ui_state::events::{Control, Event};
use ui_state::runtime::{App, Outbox};
use ui_web::editable;

const BUTTONS: [&str; 10] = ["bold", "italic", "link", "unlink", "heading", "bullet", "numbered", "undo", "redo", "start"];

struct Note;

impl App for Note {
    type State = RichText;
    type Msg = ();

    fn update(_: &mut RichText, _: (), _: &mut Outbox<()>) {}

    fn on_event(note: &mut RichText, name: &str, event: Event<'_>, _: &mut Control, _: &mut Outbox<()>) {
        match (name, event) {
            ("start", _) => editable::listen("edit", "note").unwrap(),
            ("edit", Event::Custom { detail, .. }) => {
                if editable::read(detail).is_some_and(|change| note.apply(&change)) {
                    editable::select("edit", &note.selection_text()).unwrap();
                }
            }
            (button, _) => {
                match button {
                    "bold" => note.toggle_bold(),
                    "italic" => note.toggle_italic(),
                    // An app asks for the address; `None` says it is not safe.
                    "link" => note.set_link(Link::new("https://example.org/a?b&c")),
                    "unlink" => note.set_link(None),
                    "heading" => note.set_kind(Kind::Heading1),
                    "bullet" => note.set_kind(Kind::Bullet),
                    "numbered" => note.set_kind(Kind::Numbered),
                    "undo" => _ = note.undo(),
                    _ => _ = note.redo(),
                }
                // Back from the button to the text.
                editable::select("edit", &note.selection_text()).unwrap();
            }
        }
    }

    fn view(note: &RichText) -> Element {
        let node = |tag: &str, id: &str| Node::new(tag).unwrap().attr("id", id).unwrap();
        let marks = note.marks();
        let button = |name: &str| {
            let pressed = match name {
                "bold" => marks.bold,
                "italic" => marks.italic,
                "link" => marks.link.is_some(),
                "heading" => note.kind() == Some(Kind::Heading1),
                _ => false,
            };
            let button = node("button", name).attr("data-on-click", name).unwrap();
            let button = button.attr("aria-pressed", if pressed { "true" } else { "false" }).unwrap();
            Element::node(button.child(Element::text(name)).unwrap())
        };
        let output = |id: &str, text: &str| Element::node(node("output", id).child(Element::text(text)).unwrap());
        let saved: String = note.document().view().unwrap().iter().map(render_to_string).collect();
        let mut children: Vec<Element> = BUTTONS.into_iter().map(button).collect();
        children.push(note.view("note", "Your note").unwrap());
        children.push(output("saved", &saved));
        children.push(output("at", &note.selection_text()));
        Element::node(Node::new("div").unwrap().attr("data-on-edit", "edit").unwrap().with_children(children).unwrap())
    }

    fn message(_: &str) -> Option<()> {
        None
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn ui_start() -> usize {
    ui_web::start::<Note>(RichText::default())
}
