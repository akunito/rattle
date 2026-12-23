// A page about bread: ten parts that never change, and a counter of loaves.
use json::Value;
use ui::element::{BuildError, Element};
use ui::markup;
use ui_state::runtime::{App, Outbox};
use ui_web::hydration::Hydrate;
use ui_web::islands::{Island, island};

const PARTS: [(&str, &str); 10] = [
    ("Flour", "Strong flour holds the gas."),
    ("Water", "Cool water gives you time."),
    ("Salt", "Salt slows the yeast."),
    ("Yeast", "A little yeast and a long night."),
    ("Mixing", "Mix until no dry flour is left."),
    ("Rest", "Leave the dough alone for an hour."),
    ("Shaping", "Fold it to the middle, seam down."),
    ("Proof", "A poked dent comes back slowly."),
    ("Baking", "Hot, and with steam at first."),
    ("Cooling", "Wait until the crust stops ticking."),
];

#[inline(never)] // so that its name shows whether a Wasm file has it
fn plain_part(number: usize, title: &str, text: &str) -> Result<Element, BuildError> {
    let label = if number == 1 { "First of all" } else { "And then" };
    markup!(section { id: format!("part-{number}"), h2 { { title } } small { { label } } p { { text } } })
}

/// The whole page, as the server renders it. The counter is its island.
pub fn page(loaves: u32) -> Result<Element, BuildError> {
    markup!(main {
        h1 { "Bread" }
        for (at, (title, text)) in PARTS.into_iter().enumerate() {
            { plain_part(at + 1, title, text) }
        }
        aside { class: "box", island: island::<Loaves>(&loaves) }
    })
}

pub struct Loaves;

impl App for Loaves {
    type State = u32;
    type Msg = ();

    fn message(name: &str) -> Option<()> {
        (name == "bake").then_some(())
    }

    fn update(loaves: &mut u32, _: (), _: &mut Outbox<()>) {
        *loaves = loaves.saturating_add(1);
        // The page around the island hears of it.
        ui_web::emit::emit("baked", Value::Number(f64::from(*loaves))).unwrap();
    }

    fn view(loaves: &u32) -> Element {
        markup!(button { "data-on-click": "bake", "Loaves baked: " { *loaves } }).unwrap()
    }
}

impl Hydrate for Loaves {
    fn save(loaves: &u32) -> Value {
        Value::Number(f64::from(*loaves))
    }

    fn restore(data: &Value) -> Option<u32> {
        let Value::Number(n) = data else { return None };
        let loaves = *n as u32;
        (f64::from(loaves) == *n).then_some(loaves)
    }
}

impl Island for Loaves {
    const NAME: &'static str = "loaves";
    const FILE: &'static str = "islands.wasm";
}
