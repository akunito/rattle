use super::*;
use crate::hydration::Hydrate;
use crate::islands::{Entry, Island, entry, island, resume};
use ui::element::BuildError;
use ui::render::render_to_string;

/// Where an island's code is.
trait Place: 'static {
    const FILE: &'static str;
}

struct OurSite;

impl Place for OurSite {
    const FILE: &'static str = "parts/tally.wasm";
}

struct OtherSite;

impl Place for OtherSite {
    const FILE: &'static str = "https://x.test/tally.wasm";
}

/// Shows its count.
struct Tally<P>(std::marker::PhantomData<P>);

impl<P: Place> App for Tally<P> {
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

impl<P: Place> Hydrate for Tally<P> {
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

impl<P: Place> Island for Tally<P> {
    const NAME: &'static str = "tally";
    const FILE: &'static str = P::FILE;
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
    let page = ui::markup!(main { aside { island: island::<Tally<OurSite>>(&7) } });
    assert_eq!(
        render_to_string(&page.unwrap()),
        "<main><aside data-ui-island=\"parts/tally.wasm\" data-ui-state=\"[&quot;tally&quot;,7]\"><b>7</b></aside></main>"
    );
    assert_eq!(island::<Tally<OtherSite>>(&7), Err(BuildError::BadIsland("https://x.test/tally.wasm".into())));
}

#[test]
fn the_island_that_the_page_names_starts_from_its_own_state() {
    let other: Entry = ("other", |_| 1_000_000);
    let entries = [other, entry::<Tally<OurSite>>()];
    assert_eq!(begin(br#"["tally",7]"#, &entries), r#"["b",{},["7"]]"#.len());
    assert_eq!(begin(br#"["other",7]"#, &entries), 1_000_000);
}

#[test]
fn a_page_that_names_no_island_or_an_unclear_one_starts_nothing() {
    let one = [entry::<Tally<OurSite>>()];
    for seed in [
        br#"["tall",7]"# as &[u8], br#"["tally",-7]"#, br#"["tally"]"#, br#"["tally",7,7]"#, br#"[7,"tally"]"#,
        br#"{"tally":7}"#, b"7", b"[", b"", &[0xff],
    ] {
        assert_eq!(begin(seed, &one), 0, "{:?}", String::from_utf8_lossy(seed));
    }
    let two_of_a_name = [entry::<Tally<OurSite>>(), entry::<Tally<OurSite>>()];
    assert_eq!(begin(br#"["tally",7]"#, &two_of_a_name), 0);
}
