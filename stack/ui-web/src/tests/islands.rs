use super::*;
use crate::hydration::Hydrate;
use crate::islands::{Entry, Island, entry, island, resume};
use ui::element::BuildError;
use ui::render::render_to_string;

/// Shows its count. `FILE` is the only thing that differs between two.
struct Tally<const GOOD: bool>;

impl<const GOOD: bool> App for Tally<GOOD> {
    type State = u32;
    type Msg = ();

    fn message(_: &str) -> Option<()> {
        Some(())
    }

    fn update(count: &mut u32, _: (), _: &mut Outbox<()>) {
        *count += 1;
    }

    fn view(count: &u32) -> Element {
        Element::node(Node::new("b").unwrap().child(Element::text(&count.to_string())).unwrap())
    }
}

impl<const GOOD: bool> Hydrate for Tally<GOOD> {
    fn save(count: &u32) -> Value {
        Value::Number(f64::from(*count))
    }

    fn restore(data: &Value) -> Option<u32> {
        match data {
            Value::Number(n) if *n >= 0.0 && *n < 1000.0 => Some(*n as u32),
            _ => None,
        }
    }
}

impl<const GOOD: bool> Island for Tally<GOOD> {
    const NAME: &'static str = "tally";
    const FILE: &'static str = if GOOD { "parts/tally.wasm" } else { "https://x.test/tally.wasm" };
}

fn begin(seed: &[u8], entries: &[Entry]) -> usize {
    hydration::ui_seed(seed.len());
    hydration::SEED.with_borrow_mut(|bytes| bytes.copy_from_slice(seed));
    let len = resume(entries);
    assert_eq!(resume(entries), 0, "the snapshot is used up");
    ui_stop();
    len
}

#[test]
fn an_island_carries_its_file_its_name_and_its_state() {
    let page = ui::markup!(main { aside { island: island::<Tally<true>>(&7) } });
    assert_eq!(
        render_to_string(&page.unwrap()),
        "<main><aside data-ui-island=\"parts/tally.wasm\" data-ui-state=\"[&quot;tally&quot;,7]\"><b>7</b></aside></main>"
    );
    assert_eq!(island::<Tally<false>>(&7), Err(BuildError::BadIsland("https://x.test/tally.wasm".into())));
}

#[test]
fn the_island_that_the_page_names_starts_from_its_own_state() {
    let other: Entry = ("other", |_| 1_000_000);
    let entries = [other, entry::<Tally<true>>()];
    assert_eq!(begin(br#"["tally",7]"#, &entries), r#"["b",{},["7"]]"#.len());
    assert_eq!(begin(br#"["other",7]"#, &entries), 1_000_000);
}

#[test]
fn a_page_that_names_no_island_or_an_unclear_one_starts_nothing() {
    let one = [entry::<Tally<true>>()];
    for seed in [
        br#"["tall",7]"# as &[u8], br#"["tally",-7]"#, br#"["tally"]"#, br#"["tally",7,7]"#, br#"[7,"tally"]"#,
        br#"{"tally":7}"#, b"7", b"[", b"", &[0xff],
    ] {
        assert_eq!(begin(seed, &one), 0, "{:?}", String::from_utf8_lossy(seed));
    }
    let two_of_a_name = [entry::<Tally<true>>(), entry::<Tally<true>>()];
    assert_eq!(begin(br#"["tally",7]"#, &two_of_a_name), 0);
}
