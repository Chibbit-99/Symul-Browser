use std::time::{Duration, Instant};

use symul_portable::deadline_cadence::DeadlineCadence;

#[test]
fn positive_deadline_checks_once_at_the_due_boundary() {
    let start = Instant::now();
    let period = Duration::from_millis(8);
    let due = start + period;
    let mut cadence = DeadlineCadence::start(start, period).unwrap();

    assert!(DeadlineCadence::start(start, Duration::ZERO).is_none());
    assert_eq!(cadence.next_delay(start), Some(period));
    let early = due - Duration::from_nanos(1);
    let result = cadence.on_timer(early, || panic!("early callback"));
    assert_eq!(result, None::<()>);
    assert_eq!(cadence.on_timer(due, || "done"), Some("done"));
    assert_eq!(cadence.next_delay(due), Some(period));
}

#[test]
fn late_ticks_reanchor_and_cancelled_timers_cannot_fire() {
    let start = Instant::now();
    let period = Duration::from_millis(9);
    let late = start + Duration::from_secs(2);
    let mut cadence = DeadlineCadence::start(start, period).unwrap();

    assert_eq!(cadence.next_delay(late), Some(Duration::ZERO));
    assert_eq!(cadence.on_timer(late, || 11), Some(11));
    let replayed = cadence.on_timer(late, || panic!("replayed tick"));
    assert_eq!(replayed, None::<()>);
    assert_eq!(cadence.next_delay(late), Some(period));
    cadence.cancel();
    assert_eq!(cadence.next_delay(late), None);
    let cancelled = cadence.on_timer(late + period, || panic!("cancelled"));
    assert_eq!(cancelled, None::<()>);
}
