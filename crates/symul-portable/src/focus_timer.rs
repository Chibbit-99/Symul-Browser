//! A window-local, one-shot focus countdown driven only by host samples.
//!
//! The host supplies elapsed time from a monotonic origin that stays fixed
//! for this owner. No timer is scheduled here. Time away from the UI does
//! not pause the deadline and overdue observations never replay lost ticks.

use std::{num::NonZeroU64, time::Duration};

pub const FOCUS_DURATION: Duration = Duration::from_secs(25 * 60);

/// Opaque identity of the owner and the currently rendered transition.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Receipt {
    owner: NonZeroU64,
    revision: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum State {
    Ready,
    Running { remaining_seconds: u64 },
    Finished,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct View {
    pub receipt: Receipt,
    pub state: State,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Observation {
    Sampled,
    Expired,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Rejection {
    StaleReceipt,
    ClockWentBackwards,
    DeadlineOverflow,
    RevisionExhausted,
    NotReadyToStart,
    AlreadyReady,
}

#[derive(Clone, Copy)]
enum Phase {
    Ready,
    Running { deadline: Duration },
    Finished,
}

pub struct FocusTimer {
    receipt: Receipt,
    phase: Phase,
    last_sample: Option<Duration>,
}

impl FocusTimer {
    /// The caller chooses a distinct, non-reused identity per live owner.
    pub fn new(owner: NonZeroU64) -> Self {
        Self {
            receipt: Receipt { owner, revision: 0 },
            phase: Phase::Ready,
            last_sample: None,
        }
    }

    pub fn view(&self) -> View {
        let state = match self.phase {
            Phase::Ready => State::Ready,
            Phase::Running { deadline } => {
                let remaining =
                    deadline.saturating_sub(self.last_sample.unwrap_or(Duration::ZERO));
                let remaining_seconds =
                    remaining.as_secs() + u64::from(remaining.subsec_nanos() != 0);
                State::Running { remaining_seconds }
            }
            Phase::Finished => State::Finished,
        };
        View {
            receipt: self.receipt,
            state,
        }
    }

    /// Start a fresh 25-minute period; a running timer cannot be restarted
    /// with Start. Stop is the explicit cancel/reset action.
    pub fn start(&mut self, receipt: Receipt, now: Duration) -> Result<(), Rejection> {
        self.check(receipt, now)?;
        if matches!(self.phase, Phase::Running { .. }) {
            return Err(Rejection::NotReadyToStart);
        }
        let deadline = now
            .checked_add(FOCUS_DURATION)
            .ok_or(Rejection::DeadlineOverflow)?;
        // Keep enough revisions for this start, a later expiry, and an
        // explicit reset after expiry. A live countdown cannot get stuck on
        // an exhausted transition counter.
        self.receipt
            .revision
            .checked_add(3)
            .ok_or(Rejection::RevisionExhausted)?;
        self.transition(Phase::Running { deadline }, now)
    }

    pub fn stop(&mut self, receipt: Receipt, now: Duration) -> Result<(), Rejection> {
        self.check(receipt, now)?;
        if matches!(self.phase, Phase::Ready) {
            return Err(Rejection::AlreadyReady);
        }
        self.transition(Phase::Ready, now)
    }

    /// Update the observed clock and emit the expiry only once. No elapsed
    /// work is replayed, and samples from a retired or different owner fail.
    pub fn observe(&mut self, receipt: Receipt, now: Duration) -> Result<Observation, Rejection> {
        self.check(receipt, now)?;
        if matches!(self.phase, Phase::Running { deadline } if now >= deadline) {
            self.transition(Phase::Finished, now)?;
            return Ok(Observation::Expired);
        }
        self.last_sample = Some(now);
        Ok(Observation::Sampled)
    }

    fn check(&self, receipt: Receipt, now: Duration) -> Result<(), Rejection> {
        if receipt != self.receipt {
            return Err(Rejection::StaleReceipt);
        }
        if self.last_sample.is_some_and(|last| now < last) {
            return Err(Rejection::ClockWentBackwards);
        }
        Ok(())
    }

    fn transition(&mut self, phase: Phase, now: Duration) -> Result<(), Rejection> {
        let revision = self
            .receipt
            .revision
            .checked_add(1)
            .ok_or(Rejection::RevisionExhausted)?;
        self.receipt.revision = revision;
        self.phase = phase;
        self.last_sample = Some(now);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn final_admitted_start_has_room_to_expire_and_reset() {
        let mut timer = FocusTimer::new(NonZeroU64::MIN);
        timer.receipt.revision = u64::MAX - 3;
        timer.start(timer.view().receipt, Duration::ZERO).unwrap();
        assert_eq!(
            timer.observe(timer.view().receipt, FOCUS_DURATION),
            Ok(Observation::Expired),
        );
        timer.stop(timer.view().receipt, FOCUS_DURATION).unwrap();
        let exhausted = timer.view();
        assert_eq!(exhausted.state, State::Ready);
        assert_eq!(
            timer.start(exhausted.receipt, FOCUS_DURATION),
            Err(Rejection::RevisionExhausted),
        );
        assert_eq!(timer.view(), exhausted);
    }
}
