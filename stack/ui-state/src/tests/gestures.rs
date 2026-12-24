use crate::events::Event;
use crate::events::data::{Direction, Gesture, GestureKind};
use crate::gestures::*;

/// Contacts on one element, with their times in milliseconds.
#[derive(Default)]
struct Hand {
    gestures: Gestures,
    target: u32,
}

impl Hand {
    /// The contact's gesture, then what a wake at once brings.
    fn feed(&mut self, phase: Phase, id: i32, x: f64, y: f64, ms: u32) -> Vec<(GestureKind, Gesture)> {
        let contact = Contact { phase, id, target: self.target, x, y, at: f64::from(ms) / 1000.0 };
        let first = self.gestures.contact(contact);
        let again = self.gestures.contact(Contact { phase: Phase::Wake, ..contact });
        let typed = |event| match event {
            Event::Gesture(kind, gesture) => (kind, gesture),
            other => panic!("{other:?}"),
        };
        first.into_iter().chain(again).map(typed).collect()
    }

    fn kinds(&mut self, phase: Phase, id: i32, x: f64, y: f64, ms: u32) -> Vec<GestureKind> {
        self.feed(phase, id, x, y, ms).into_iter().map(|(kind, _)| kind).collect()
    }

    fn tap(&mut self, x: f64, y: f64, ms: u32) -> Vec<GestureKind> {
        assert!(self.feed(Phase::Down, 1, x, y, ms).is_empty());
        self.kinds(Phase::Up, 1, x, y, ms + 50)
    }
}

use GestureKind::{DoubleTap, LongPress, Pinch, Swipe, Tap};

#[test]
fn a_short_still_touch_is_a_tap() {
    let mut hand = Hand::default();
    assert!(hand.feed(Phase::Down, 7, 100.0, 50.0, 0).is_empty());
    // A finger is never quite still.
    assert!(hand.feed(Phase::Move, 7, 104.0, 53.0, 40).is_empty());
    let at = Gesture { x: 103.0, y: 52.0, dx: 0.0, dy: 0.0, scale: 1.0, ended: true };
    assert_eq!(hand.feed(Phase::Up, 7, 103.0, 52.0, 90), [(Tap, at)]);
    // The finger is gone.
    assert!(hand.feed(Phase::Up, 7, 103.0, 52.0, 95).is_empty());
}

#[test]
fn a_second_tap_nearby_in_time_is_a_tap_and_a_double_tap() {
    let mut hand = Hand::default();
    assert_eq!(hand.tap(10.0, 10.0, 0), [Tap]);
    assert_eq!(hand.tap(20.0, 10.0, 250), [Tap, DoubleTap]);
    // The third starts a new pair.
    assert_eq!(hand.tap(10.0, 10.0, 400), [Tap]);
    assert_eq!(hand.tap(10.0, 10.0, 550), [Tap, DoubleTap]);
    // Too late, then too far.
    assert_eq!(hand.tap(10.0, 10.0, 1000), [Tap]);
    assert_eq!(hand.tap(10.0, 10.0, 1400), [Tap]);
    assert_eq!(hand.tap(60.0, 10.0, 1500), [Tap]);
    // Two keys of a keypad are close, but they are two elements.
    hand.target = 1;
    assert_eq!(hand.tap(60.0, 10.0, 1600), [Tap]);
}

#[test]
fn a_finger_held_still_is_one_long_press_and_no_tap() {
    let mut hand = Hand::default();
    hand.feed(Phase::Down, 1, 5.0, 6.0, 1000);
    assert_eq!(hand.gestures.next_deadline(), Some(1.0 + LONG_PRESS));
    assert!(hand.feed(Phase::Wake, 0, 0.0, 0.0, 1499).is_empty());
    let at = Gesture { x: 5.0, y: 6.0, dx: 0.0, dy: 0.0, scale: 1.0, ended: true };
    assert_eq!(hand.feed(Phase::Wake, 0, 0.0, 0.0, 1500), [(LongPress, at)]);
    assert_eq!(hand.gestures.next_deadline(), None);
    assert!(hand.feed(Phase::Wake, 0, 0.0, 0.0, 1600).is_empty());
    assert!(hand.feed(Phase::Up, 1, 5.0, 6.0, 1700).is_empty());
    // A renderer whose timer is late still tells a press from a tap.
    hand.gestures.contact(Contact { phase: Phase::Down, id: 1, target: 0, x: 5.0, y: 6.0, at: 2.0 });
    assert_eq!(hand.kinds(Phase::Up, 1, 5.0, 6.0, 2600), [LongPress]);
    // A finger that strayed is not pressing, even if it comes back.
    hand.feed(Phase::Down, 1, 0.0, 0.0, 3000);
    hand.feed(Phase::Move, 1, 11.0, 0.0, 3100);
    hand.feed(Phase::Move, 1, 0.0, 0.0, 3200);
    assert_eq!(hand.gestures.next_deadline(), None);
    assert!(hand.feed(Phase::Up, 1, 0.0, 0.0, 3900).is_empty());
}

#[test]
fn a_wake_at_the_deadline_is_a_long_press_whenever_the_touch_began() {
    for tenth in 0..20_000 {
        let ms = f64::from(tenth) / 10.0;
        let down = Contact { phase: Phase::Down, id: 1, target: 0, x: 0.0, y: 0.0, at: ms / 1000.0 };
        // A renderer waits for the deadline, or adds the time in its own unit.
        for own_unit in [false, true] {
            let mut gestures = Gestures::default();
            gestures.contact(down);
            let deadline = gestures.next_deadline().unwrap();
            let at = if own_unit { (ms + LONG_PRESS * 1000.0) / 1000.0 } else { deadline };
            let pressed = gestures.contact(Contact { phase: Phase::Wake, at, ..down });
            assert!(matches!(pressed, Some(Event::Gesture(LongPress, _))), "down at {ms} ms, woken at {at} s");
        }
    }
}

#[test]
fn a_quick_long_move_is_a_swipe_with_a_direction() {
    let mut hand = Hand::default();
    let ways = [(-50.0, 20.0, Direction::Left), (50.0, 20.0, Direction::Right), (9.0, -40.0, Direction::Up), (9.0, 40.0, Direction::Down)];
    for (i, (dx, dy, way)) in ways.into_iter().enumerate() {
        let start = i as u32 * 1000;
        hand.feed(Phase::Down, 1, 100.0, 100.0, start);
        // The last place comes with the finger lifting, not a move.
        let done = hand.feed(Phase::Up, 1, 100.0 + dx, 100.0 + dy, start + 200);
        assert_eq!(done, [(Swipe, Gesture { x: 100.0 + dx, y: 100.0 + dy, dx, dy, scale: 1.0, ended: true })]);
        assert_eq!(done[0].1.direction(), way);
    }
    // Too slow, then too short.
    hand.feed(Phase::Down, 1, 0.0, 0.0, 5000);
    hand.feed(Phase::Move, 1, 50.0, 0.0, 5100);
    assert!(hand.feed(Phase::Up, 1, 90.0, 0.0, 5501).is_empty());
    hand.feed(Phase::Down, 1, 0.0, 0.0, 6000);
    assert!(hand.feed(Phase::Up, 1, 29.0, 0.0, 6100).is_empty());
}

#[test]
fn two_fingers_pinch_from_where_the_second_came_down() {
    let mut hand = Hand::default();
    hand.feed(Phase::Down, 1, 0.0, 0.0, 0);
    hand.feed(Phase::Move, 1, 100.0, 0.0, 50);
    assert!(hand.feed(Phase::Down, 2, 200.0, 0.0, 100).is_empty());
    let going = Gesture { x: 200.0, y: 0.0, dx: 50.0, dy: 0.0, scale: 2.0, ended: false };
    assert_eq!(hand.feed(Phase::Move, 2, 300.0, 0.0, 150), [(Pinch, going)]);
    // A third finger plays no part.
    assert!(hand.feed(Phase::Down, 3, 0.0, 0.0, 160).is_empty());
    assert!(hand.feed(Phase::Move, 3, 9.0, 0.0, 170).is_empty());
    assert!(hand.feed(Phase::Up, 3, 9.0, 0.0, 180).is_empty());
    // Held longer than a press, it is still a pinch.
    let done = Gesture { x: 125.0, y: 0.0, dx: -25.0, dy: 0.0, scale: 0.5, ended: true };
    assert_eq!(hand.feed(Phase::Up, 2, 150.0, 0.0, 900), [(Pinch, done)]);
    // The finger left over does nothing by itself.
    assert!(hand.feed(Phase::Up, 1, 100.0, 0.0, 920).is_empty());
    assert_eq!(hand.tap(0.0, 0.0, 1000), [Tap]);
    // Fingers at one point have a scale all the same.
    hand.feed(Phase::Down, 1, 0.0, 0.0, 2000);
    hand.feed(Phase::Down, 2, 0.0, 0.0, 2000);
    assert_eq!(hand.feed(Phase::Move, 2, 3.0, 4.0, 2010)[0].1.scale, 5.0);
}

#[test]
fn a_touch_the_system_takes_over_is_no_gesture() {
    let mut hand = Hand::default();
    hand.feed(Phase::Down, 1, 0.0, 0.0, 0);
    assert!(hand.feed(Phase::Cancel, 1, 0.0, 0.0, 50).is_empty());
    hand.feed(Phase::Down, 1, 0.0, 0.0, 1000);
    assert!(hand.feed(Phase::Cancel, 1, 0.0, 0.0, 1600).is_empty());
    // A pinch still ends, where its fingers last were: a cancelled
    // contact has no place of its own.
    hand.feed(Phase::Down, 1, 0.0, 0.0, 2000);
    hand.feed(Phase::Down, 2, 10.0, 0.0, 2000);
    hand.feed(Phase::Move, 2, 20.0, 0.0, 2010);
    let done = hand.feed(Phase::Cancel, 2, 0.0, 0.0, 2020);
    assert_eq!(done, [(Pinch, Gesture { x: 10.0, y: 0.0, dx: 5.0, dy: 0.0, scale: 2.0, ended: true })]);
}

#[test]
fn a_finger_whose_lift_was_lost_does_not_block_the_next() {
    let mut hand = Hand::default();
    hand.feed(Phase::Down, 1, 0.0, 0.0, 0);
    assert_eq!(hand.tap(0.0, 0.0, 1000), [Tap]);
    // Nor does one on another element.
    hand.feed(Phase::Down, 2, 0.0, 0.0, 2000);
    hand.target = 1;
    assert_eq!(hand.tap(0.0, 0.0, 3000), [Tap]);
}

#[test]
fn the_limits_of_a_gesture_belong_to_it() {
    let mut hand = Hand::default();
    // Exactly the slop is still, a little more is not.
    hand.feed(Phase::Down, 1, 0.0, 0.0, 0);
    assert_eq!(hand.kinds(Phase::Up, 1, 6.0, 8.0, 10), [Tap]);
    hand.target = 1;
    hand.feed(Phase::Down, 1, 0.0, 0.0, 1000);
    assert!(hand.feed(Phase::Up, 1, 6.0, 8.5, 1010).is_empty());
    // The second tap 40 away and 0.25 s after the first one's end.
    assert_eq!(hand.tap(0.0, 0.0, 2000), [Tap]);
    assert_eq!(hand.tap(24.0, 32.0, 2300), [Tap, DoubleTap]);
    assert_eq!(hand.tap(0.0, 0.0, 3000), [Tap]);
    assert_eq!(hand.tap(24.0, 33.0, 3300), [Tap]);
    // The shortest swipe, and the slowest.
    hand.target = 2;
    hand.feed(Phase::Down, 1, 0.0, 0.0, 0);
    assert_eq!(hand.kinds(Phase::Up, 1, 18.0, 24.0, 500), [Swipe]);
    hand.feed(Phase::Down, 1, 0.0, 0.0, 1000);
    assert!(hand.feed(Phase::Up, 1, 18.0, 23.5, 1100).is_empty());
}

#[test]
fn a_double_tap_wants_its_wake_at_once_and_a_new_touch_ends_the_wait() {
    let mut gestures = Gestures::default();
    let mut feed = |phase, at| {
        let event = gestures.contact(Contact { phase, id: 1, target: 0, x: 3.0, y: 4.0, at });
        (event.is_some(), gestures.next_deadline())
    };
    assert_eq!(feed(Phase::Down, 1.0), (false, Some(1.5)));
    assert_eq!(feed(Phase::Up, 1.125), (true, None));
    assert_eq!(feed(Phase::Down, 1.25), (false, Some(1.75)));
    assert_eq!(feed(Phase::Up, 1.375), (true, Some(1.25)), "a time already past");
    assert_eq!(feed(Phase::Down, 1.5), (false, Some(2.0)), "not told in time");
    assert_eq!(feed(Phase::Wake, 1.5), (false, Some(2.0)));
}
