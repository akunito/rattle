// The page of examples/islands.rs as one app, to compare: test_islands.py.
#[path = "../examples/islands/page.rs"]
pub mod page;

use json::Value;
use ui::element::Element;
use ui_state::runtime::{App, Outbox};
use ui_web::hydration::{self, Hydrate};

struct Whole;

impl App for Whole {
    type State = u32;
    type Msg = ();

    fn message(name: &str) -> Option<()> {
        page::Loaves::message(name)
    }

    fn update(loaves: &mut u32, message: (), out: &mut Outbox<()>) {
        page::Loaves::update(loaves, message, out);
    }

    fn view(loaves: &u32) -> Element {
        page::page(*loaves).unwrap()
    }
}

impl Hydrate for Whole {
    fn save(loaves: &u32) -> Value {
        page::Loaves::save(loaves)
    }

    fn restore(data: &Value) -> Option<u32> {
        page::Loaves::restore(data)
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn ui_hydrate() -> usize {
    hydration::resume::<Whole>()
}
