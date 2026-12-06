use std::{num::NonZeroU64, time::Duration};
use symul_portable::focus_timer::{FOCUS_DURATION, FocusTimer, Observation, Rejection, State};

fn owner(id: u64) -> NonZeroU64 {
    NonZeroU64::new(id).unwrap()
}

fn seconds(seconds: u64) -> Duration {
    Duration::from_secs(seconds)
}

fn assert_seconds(timer: &FocusTimer, remaining_seconds: u64) {
    assert_eq!(timer.view().state, State::Running { remaining_seconds });
}

#[test]
fn fixed_preset_uses_ceiling_seconds_until_the_exact_deadline() {
    let mut timer = FocusTimer::new(owner(1));
    assert_eq!(timer.view().state, State::Ready);
    assert_eq!(FOCUS_DURATION, seconds(1500));

    let start = seconds(10);
    timer.start(timer.view().receipt, start).unwrap();
    let running = timer.view().receipt;
    assert_seconds(&timer, 1500);
    timer
        .observe(running, start + Duration::from_millis(999))
        .unwrap();
    assert_seconds(&timer, 1500);
    timer.observe(running, start + seconds(1)).unwrap();
    assert_seconds(&timer, 1499);
    timer
        .observe(running, start + FOCUS_DURATION - Duration::from_nanos(1))
        .unwrap();
    assert_seconds(&timer, 1);

    assert_eq!(
        timer.observe(running, start + FOCUS_DURATION),
        Ok(Observation::Expired),
    );
    assert_eq!(timer.view().state, State::Finished);
}

#[test]
fn overdue_completion_is_single_and_never_auto_starts_another_period() {
    let mut timer = FocusTimer::new(owner(1));
    timer.start(timer.view().receipt, seconds(4)).unwrap();
    let running = timer.view().receipt;
    assert_eq!(
        timer.observe(running, seconds(9000)),
        Ok(Observation::Expired),
    );
    assert_eq!(
        timer.observe(running, seconds(9001)),
        Err(Rejection::StaleReceipt),
    );
    let finished = timer.view();
    assert_eq!(
        timer.observe(finished.receipt, seconds(9001)),
        Ok(Observation::Sampled),
    );
    assert_eq!(timer.view(), finished);
    assert_eq!(
        timer.observe(finished.receipt, seconds(90_000)),
        Ok(Observation::Sampled),
    );
    assert_eq!(timer.view().state, State::Finished);
}

#[test]
fn same_window_actions_need_a_fresh_revision_and_stop_cancels() {
    let mut timer = FocusTimer::new(owner(1));
    let ready = timer.view().receipt;
    timer.start(ready, seconds(10)).unwrap();
    let running = timer.view().receipt;
    assert_eq!(
        timer.stop(ready, seconds(1900)),
        Err(Rejection::StaleReceipt),
    );
    assert_eq!(
        timer.start(running, seconds(11)),
        Err(Rejection::NotReadyToStart),
    );
    // Should still be possible to stop before the stale action's future time.
    timer.stop(running, seconds(12)).unwrap();
    assert_eq!(timer.view().state, State::Ready);
    assert_eq!(
        timer.observe(running, seconds(5000)),
        Err(Rejection::StaleReceipt),
    );
    let reset = timer.view().receipt;
    assert_eq!(
        timer.observe(reset, seconds(5000)),
        Ok(Observation::Sampled),
    );
    assert_eq!(
        timer.stop(reset, seconds(5000)),
        Err(Rejection::AlreadyReady),
    );
    timer.start(reset, seconds(5000)).unwrap();
    assert_seconds(&timer, 1500);
}

#[test]
fn an_explicit_overdue_stop_cancels_an_unobserved_expiry() {
    let mut timer = FocusTimer::new(owner(1));
    timer.start(timer.view().receipt, seconds(10)).unwrap();
    let running = timer.view().receipt;
    timer.stop(running, seconds(4000)).unwrap();
    assert_eq!(timer.view().state, State::Ready);
    assert_eq!(
        timer.observe(running, seconds(4000)),
        Err(Rejection::StaleReceipt),
    );
    assert_eq!(
        timer.observe(timer.view().receipt, seconds(4000)),
        Ok(Observation::Sampled),
    );
}

#[test]
fn backwards_clock_and_deadline_overflow_do_not_change_the_state() {
    let mut timer = FocusTimer::new(owner(1));
    let ready = timer.view();
    assert_eq!(
        timer.start(ready.receipt, Duration::MAX),
        Err(Rejection::DeadlineOverflow),
    );
    assert_eq!(timer.view(), ready);

    let near_limit = Duration::MAX - FOCUS_DURATION;
    timer.start(ready.receipt, near_limit).unwrap();
    let running = timer.view();
    assert_eq!(
        timer.observe(running.receipt, near_limit - Duration::from_nanos(1)),
        Err(Rejection::ClockWentBackwards),
    );
    assert_eq!(
        timer.stop(running.receipt, near_limit - Duration::from_nanos(1)),
        Err(Rejection::ClockWentBackwards),
    );
    assert_eq!(timer.view(), running);
    assert_eq!(
        timer.observe(running.receipt, Duration::MAX),
        Ok(Observation::Expired),
    );
    let finished = timer.view().receipt;
    assert_eq!(
        timer.start(finished, Duration::MAX - Duration::from_nanos(1)),
        Err(Rejection::ClockWentBackwards),
    );
    timer.stop(finished, Duration::MAX).unwrap();
    assert_eq!(timer.view().state, State::Ready);
}

#[test]
fn receipts_and_time_samples_are_independent_between_owners() {
    let mut first = FocusTimer::new(owner(1));
    let mut second = FocusTimer::new(owner(2));
    let first_ready = first.view().receipt;
    assert_eq!(
        second.start(first_ready, seconds(99_000)),
        Err(Rejection::StaleReceipt),
    );
    assert_eq!(second.view().state, State::Ready);
    first.start(first_ready, seconds(100)).unwrap();
    second.start(second.view().receipt, seconds(1)).unwrap();
    assert_eq!(
        second.observe(first.view().receipt, seconds(99_000)),
        Err(Rejection::StaleReceipt),
    );
    assert_eq!(
        second.stop(first.view().receipt, seconds(99_000)),
        Err(Rejection::StaleReceipt),
    );
    first.observe(first.view().receipt, seconds(101)).unwrap();
    assert_seconds(&first, 1499);
    assert_seconds(&second, 1500);
}
