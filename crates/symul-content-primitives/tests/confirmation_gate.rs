use std::time::Duration;

use symul_content_primitives::confirmation_gate::{ConfirmationGate, PressResult};

fn ms(now: u64) -> Duration {
    Duration::from_millis(now)
}

#[test]
fn repeated_or_duplicate_down_cannot_replace_a_release_and_a_new_press() {
    let mut gate = ConfirmationGate::new(ms(10)).unwrap();
    assert_eq!(gate.press(ms(1), false), PressResult::Armed);
    assert_eq!(gate.press(ms(2), true), PressResult::Ignored);
    assert_eq!(gate.press(ms(3), false), PressResult::Ignored);
    gate.release();
    assert_eq!(gate.press(ms(4), true), PressResult::Ignored);
    assert_eq!(gate.press(ms(5), false), PressResult::Confirmed);
    gate.release();
    assert_eq!(gate.press(ms(6), false), PressResult::Armed);
}

#[test]
fn exact_deadline_and_reversed_timestamps_never_confirm() {
    assert!(ConfirmationGate::new(Duration::ZERO).is_none());
    let mut gate = ConfirmationGate::new(ms(20)).unwrap();
    assert_eq!(gate.press(ms(50), false), PressResult::Armed);
    gate.release();
    assert_eq!(gate.press(ms(70), false), PressResult::Armed);
    gate.release();
    assert_eq!(gate.press(ms(69), false), PressResult::Armed);
    gate.release();
    assert_eq!(gate.press(ms(88), false), PressResult::Confirmed);
}

#[test]
fn focus_loss_disarms_and_discards_a_stale_repeat() {
    let mut gate = ConfirmationGate::new(ms(25)).unwrap();
    assert_eq!(gate.press(ms(10), false), PressResult::Armed);
    assert!(gate.is_armed(ms(11)));
    gate.blur();
    assert!(!gate.is_armed(ms(12)));
    assert_eq!(gate.press(ms(13), true), PressResult::Ignored);
    assert_eq!(gate.press(ms(14), false), PressResult::Armed);
}
