// Work in a browser worker as a future that belongs to an action: starting it
// again drops the earlier work, and leaving stops it. The browser test
// (stack/ui-web/test_work.py) reads the text of #answer.

use std::task::{Context, Waker};
use ui::element::{Element, Node};
use ui_state::action::{Action, Policy, State};
use ui_state::events::{Control, Event};
use ui_state::runtime::{App, Outbox};
use ui_web::workers::{self, Failure};

struct Heavy;

fn add_up(rounds: &str) -> String {
    let rounds: u32 = rounds.parse().expect("the number of rounds");
    let sum = (0..rounds).fold(0_u32, |sum, n| std::hint::black_box(sum.wrapping_add(n)));
    format!("{rounds} rounds gave {sum}")
}

fn work() -> Action<&'static str, String, Failure> {
    Action::new(Policy::CancelPrevious, |rounds| workers::call("sum", add_up, rounds))
}

impl App for Heavy {
    type State = Action<&'static str, String, Failure>;
    type Msg = ();

    fn update(_: &mut Self::State, _: (), _: &mut Outbox<()>) {}

    fn on_event(sum: &mut Self::State, name: &str, _: Event<'_>, _: &mut Control, _: &mut Outbox<()>) {
        match name {
            "short" => sum.start("1000"),
            "long" => sum.start("4000000000"),
            "wrong" => sum.start("many"),
            "leave" => *sum = work(),
            _ => {}
        }
        // The event on the channel is what wakes it.
        sum.poll(&mut Context::from_waker(Waker::noop()));
    }

    fn view(sum: &Self::State) -> Element {
        let mut root = Node::new("div").unwrap().attr("data-on-sum", "sum").unwrap();
        for name in ["short", "long", "wrong", "leave"] {
            let button = Node::new("button").unwrap().attr("data-on-click", name).unwrap().attr("id", name).unwrap();
            root = root.child(Element::node(button.child(Element::text(name)).unwrap())).unwrap();
        }
        let answer = match sum.state() {
            State::Done(text) => text.clone(),
            other => format!("{other:?}"),
        };
        let output = Node::new("output").unwrap().attr("id", "answer").unwrap();
        Element::node(root.child(Element::node(output.child(Element::text(&answer)).unwrap())).unwrap())
    }

    fn message(_: &str) -> Option<()> {
        None
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn ui_start() -> usize {
    ui_web::start::<Heavy>(work())
}
