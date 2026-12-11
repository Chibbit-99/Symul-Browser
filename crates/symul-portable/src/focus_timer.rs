//! Window-local focus countdowns and deliberate rounds driven by host samples.
//!
//! The host supplies elapsed time from a monotonic origin that stays fixed
//! for this owner. No timer is scheduled here. Time away from the UI does
//! not pause the deadline; only an explicit Pause freezes the exact remainder.

use std::{num::NonZeroU64, time::Duration};

pub const FOCUS_DURATION: Duration = Duration::from_secs(25 * 60);
const ROUND_BREAK: Duration = Duration::from_secs(5 * 60);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Preset {
    ShortBreak,
    Focus15,
    DeepFocus,
}

impl Preset {
    fn duration(self) -> Duration {
        Duration::from_secs(match self {
            Self::ShortBreak => 5 * 60,
            Self::Focus15 => 15 * 60,
            Self::DeepFocus => 50 * 60,
        })
    }
}

/// A bounded local one-shot period in five-minute increments.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CustomMinutes(u8);

impl CustomMinutes {
    pub const DEFAULT: Self = Self(25);

    pub fn new(minutes: u8) -> Option<Self> {
        let is_valid = (5..=90).contains(&minutes) && minutes.checked_rem(5) == Some(0);
        is_valid.then_some(Self(minutes))
    }

    pub fn minutes(self) -> u8 {
        self.0
    }

    pub fn step(self, increase: bool) -> Option<Self> {
        Self::new(if increase {
            self.0.checked_add(5)?
        } else {
            self.0.checked_sub(5)?
        })
    }
}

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
    Paused { remaining_seconds: u64 },
    Finished,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct View {
    pub receipt: Receipt,
    pub state: State,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RoundPhase {
    Focus,
    Break,
}

impl RoundPhase {
    fn next(self) -> Self {
        match self {
            Self::Focus => Self::Break,
            Self::Break => Self::Focus,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RoundCadence {
    Standard,
    Short,
}

impl RoundCadence {
    pub fn focus_minutes(self) -> u64 {
        match self {
            Self::Standard => 25,
            Self::Short => 15,
        }
    }

    fn duration(self, phase: RoundPhase) -> Duration {
        match phase {
            RoundPhase::Focus => Duration::from_secs(self.focus_minutes() * 60),
            RoundPhase::Break => ROUND_BREAK,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RoundEnd {
    Elapsed,
    Early,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Round {
    pub cadence: RoundCadence,
    pub phase: RoundPhase,
    pub ended: Option<RoundEnd>,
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
    NotRunning,
    NotPaused,
    DeadlineReached,
    NotInRounds,
    NotAtRoundBoundary,
}

#[derive(Clone, Copy)]
enum Phase {
    Ready,
    Running { deadline: Duration },
    Paused { remaining: Duration },
    Finished,
}

pub struct FocusTimer {
    receipt: Receipt,
    phase: Phase,
    period: Duration,
    round: Option<Round>,
    last_sample: Option<Duration>,
}

impl FocusTimer {
    /// The caller chooses a distinct, non-reused identity per live owner.
    pub fn new(owner: NonZeroU64) -> Self {
        Self {
            receipt: Receipt { owner, revision: 0 },
            phase: Phase::Ready,
            period: FOCUS_DURATION,
            round: None,
            last_sample: None,
        }
    }

    pub fn view(&self) -> View {
        let state = match self.phase {
            Phase::Ready => State::Ready,
            Phase::Running { deadline } => {
                let remaining = deadline.saturating_sub(self.last_sample.unwrap_or(Duration::ZERO));
                State::Running {
                    remaining_seconds: ceiling_seconds(remaining),
                }
            }
            Phase::Paused { remaining } => State::Paused {
                remaining_seconds: ceiling_seconds(remaining),
            },
            Phase::Finished => State::Finished,
        };
        View {
            receipt: self.receipt,
            state,
        }
    }

    /// Start a fresh 25-minute period when ready or finished.
    pub fn start(&mut self, receipt: Receipt, now: Duration) -> Result<(), Rejection> {
        self.start_duration(receipt, now, FOCUS_DURATION)
    }

    /// Start one alternate countdown without changing the default duration.
    pub fn start_preset(
        &mut self,
        receipt: Receipt,
        now: Duration,
        preset: Preset,
    ) -> Result<(), Rejection> {
        self.start_duration(receipt, now, preset.duration())
    }

    pub fn start_custom(
        &mut self,
        receipt: Receipt,
        now: Duration,
        minutes: CustomMinutes,
    ) -> Result<(), Rejection> {
        let duration = Duration::from_secs(u64::from(minutes.minutes()) * 60);
        self.start_duration(receipt, now, duration)
    }

    fn start_duration(
        &mut self,
        receipt: Receipt,
        now: Duration,
        duration: Duration,
    ) -> Result<(), Rejection> {
        self.check(receipt, now)?;
        if self.round.is_some() || !matches!(self.phase, Phase::Ready | Phase::Finished) {
            return Err(Rejection::NotReadyToStart);
        }
        self.begin_period(now, duration)
    }

    pub fn round(&self) -> Option<Round> {
        self.round
    }

    /// Opt into alternating periods; each later period needs its own press.
    pub fn start_rounds(&mut self, receipt: Receipt, now: Duration) -> Result<(), Rejection> {
        self.start_rounds_with_cadence(receipt, now, RoundCadence::Standard)
    }

    /// Choose an immutable cadence for this one window-local rounds run.
    pub fn start_rounds_with_cadence(
        &mut self,
        receipt: Receipt,
        now: Duration,
        cadence: RoundCadence,
    ) -> Result<(), Rejection> {
        self.start_duration(receipt, now, cadence.duration(RoundPhase::Focus))?;
        self.round = Some(Round {
            cadence,
            phase: RoundPhase::Focus,
            ended: None,
        });
        Ok(())
    }

    /// End only the current period. This never starts the next period.
    pub fn end_round_early(&mut self, receipt: Receipt, now: Duration) -> Result<(), Rejection> {
        self.check(receipt, now)?;
        let mut round = self.round.ok_or(Rejection::NotInRounds)?;
        match self.phase {
            Phase::Running { deadline } if now >= deadline => {
                return Err(Rejection::DeadlineReached);
            }
            Phase::Running { .. } | Phase::Paused { .. } => {}
            _ => return Err(Rejection::NotAtRoundBoundary),
        }
        self.transition(Phase::Finished, now)?;
        round.ended = Some(RoundEnd::Early);
        self.round = Some(round);
        Ok(())
    }

    /// Confirm the exact next phase on the still-current boundary.
    pub fn advance_round(
        &mut self,
        receipt: Receipt,
        now: Duration,
        next: RoundPhase,
    ) -> Result<(), Rejection> {
        self.check(receipt, now)?;
        let round = self.round.ok_or(Rejection::NotInRounds)?;
        if !matches!(self.phase, Phase::Finished)
            || round.ended.is_none()
            || round.phase.next() != next
        {
            return Err(Rejection::NotAtRoundBoundary);
        }
        self.begin_period(now, round.cadence.duration(next))?;
        self.round = Some(Round {
            cadence: round.cadence,
            phase: next,
            ended: None,
        });
        Ok(())
    }

    /// Start the full original period again, only from an explicit pause.
    pub fn restart_paused(&mut self, receipt: Receipt, now: Duration) -> Result<(), Rejection> {
        self.check(receipt, now)?;
        if !matches!(self.phase, Phase::Paused { .. }) {
            return Err(Rejection::NotPaused);
        }
        self.begin_period(now, self.period)
    }

    fn begin_period(&mut self, now: Duration, duration: Duration) -> Result<(), Rejection> {
        let deadline = now
            .checked_add(duration)
            .ok_or(Rejection::DeadlineOverflow)?;
        // Keep enough revisions for this start, a later expiry, and an
        // explicit reset after expiry. A live countdown cannot get stuck on
        // an exhausted transition counter.
        self.receipt
            .revision
            .checked_add(3)
            .ok_or(Rejection::RevisionExhausted)?;
        self.transition(Phase::Running { deadline }, now)?;
        self.period = duration;
        Ok(())
    }

    /// Freeze time at the press, not at the last painted sample.
    pub fn pause(&mut self, receipt: Receipt, now: Duration) -> Result<(), Rejection> {
        self.check(receipt, now)?;
        let Phase::Running { deadline } = self.phase else {
            return Err(Rejection::NotRunning);
        };
        let Some(remaining) = deadline.checked_sub(now).filter(|time| !time.is_zero()) else {
            // Leave the real expiry to observation; never create a 00:00 pause.
            return Err(Rejection::DeadlineReached);
        };
        // A pause must leave enough revisions to resume, expire, and reset.
        self.receipt
            .revision
            .checked_add(4)
            .ok_or(Rejection::RevisionExhausted)?;
        self.transition(Phase::Paused { remaining }, now)
    }

    /// Resume the same countdown, without rounding the original remainder.
    pub fn resume(&mut self, receipt: Receipt, now: Duration) -> Result<(), Rejection> {
        self.check(receipt, now)?;
        let Phase::Paused { remaining } = self.phase else {
            return Err(Rejection::NotPaused);
        };
        let deadline = now
            .checked_add(remaining)
            .ok_or(Rejection::DeadlineOverflow)?;
        self.transition(Phase::Running { deadline }, now)
    }

    pub fn stop(&mut self, receipt: Receipt, now: Duration) -> Result<(), Rejection> {
        self.check(receipt, now)?;
        if matches!(self.phase, Phase::Ready) {
            return Err(Rejection::AlreadyReady);
        }
        self.transition(Phase::Ready, now)?;
        self.round = None;
        Ok(())
    }

    /// Update the observed clock and emit the expiry only once. No elapsed
    /// work is replayed, and samples from a retired or different owner fail.
    pub fn observe(&mut self, receipt: Receipt, now: Duration) -> Result<Observation, Rejection> {
        self.check(receipt, now)?;
        if matches!(self.phase, Phase::Running { deadline } if now >= deadline) {
            self.transition(Phase::Finished, now)?;
            if let Some(round) = &mut self.round {
                round.ended = Some(RoundEnd::Elapsed);
            }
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

fn ceiling_seconds(time: Duration) -> u64 {
    time.as_secs() + u64::from(time.subsec_nanos() != 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_rounds_keep_their_exact_cadence_across_pause_restart_and_boundaries() {
        let mut timer = FocusTimer::new(NonZeroU64::new(51).unwrap());
        let mut other = FocusTimer::new(NonZeroU64::new(52).unwrap());
        let now = Duration::ZERO;
        let pristine = timer.view().receipt;
        timer
            .start_rounds_with_cadence(pristine, now, RoundCadence::Short)
            .unwrap();
        assert_eq!(timer.round().unwrap().cadence, RoundCadence::Short);
        assert_eq!(
            timer.view().state,
            State::Running {
                remaining_seconds: 900
            }
        );
        assert_eq!(
            timer.start_rounds(pristine, now),
            Err(Rejection::StaleReceipt)
        );
        assert_eq!(
            timer.start_rounds(timer.view().receipt, now),
            Err(Rejection::NotReadyToStart)
        );
        other.start_rounds(other.view().receipt, now).unwrap();
        assert_eq!(other.round().unwrap().cadence, RoundCadence::Standard);
        assert_eq!(
            other.view().state,
            State::Running {
                remaining_seconds: 1500
            }
        );

        let paused_at = Duration::from_secs(3);
        timer.pause(timer.view().receipt, paused_at).unwrap();
        timer
            .restart_paused(timer.view().receipt, paused_at)
            .unwrap();
        assert_eq!(
            timer.view().state,
            State::Running {
                remaining_seconds: 900
            }
        );
        timer
            .end_round_early(timer.view().receipt, paused_at)
            .unwrap();
        assert_eq!(timer.view().state, State::Finished);
        let finished = timer.view().receipt;
        timer
            .advance_round(finished, paused_at, RoundPhase::Break)
            .unwrap();
        assert_eq!(
            timer.view().state,
            State::Running {
                remaining_seconds: 300
            }
        );
        assert_eq!(
            timer.advance_round(finished, paused_at, RoundPhase::Focus),
            Err(Rejection::StaleReceipt)
        );
        timer
            .end_round_early(timer.view().receipt, paused_at)
            .unwrap();
        timer
            .advance_round(timer.view().receipt, paused_at, RoundPhase::Focus)
            .unwrap();
        assert_eq!(
            timer.view().state,
            State::Running {
                remaining_seconds: 900
            }
        );
        assert_eq!(timer.round().unwrap().cadence, RoundCadence::Short);

        timer.stop(timer.view().receipt, paused_at).unwrap();
        assert!(timer.round().is_none());
        timer.start_rounds(timer.view().receipt, paused_at).unwrap();
        assert_eq!(timer.round().unwrap().cadence, RoundCadence::Standard);
        assert_eq!(
            timer.view().state,
            State::Running {
                remaining_seconds: 1500
            }
        );
    }

    #[test]
    fn rounds_wait_on_each_real_boundary_and_do_not_catch_up() {
        let mut timer = FocusTimer::new(NonZeroU64::new(1).unwrap());
        let mut other = FocusTimer::new(NonZeroU64::new(2).unwrap());
        let ready = timer.view().receipt;
        timer.start_rounds(ready, Duration::ZERO).unwrap();
        let focus = timer.view().receipt;
        assert_eq!(timer.round().unwrap().phase, RoundPhase::Focus);
        assert_eq!(
            timer.advance_round(focus, Duration::ZERO, RoundPhase::Break),
            Err(Rejection::NotAtRoundBoundary)
        );
        assert_eq!(
            other.advance_round(focus, Duration::ZERO, RoundPhase::Break),
            Err(Rejection::StaleReceipt)
        );
        assert_eq!(
            timer.end_round_early(focus, FOCUS_DURATION),
            Err(Rejection::DeadlineReached)
        );
        assert_eq!(
            timer.observe(focus, FOCUS_DURATION),
            Ok(Observation::Expired)
        );
        assert_eq!(timer.round().unwrap().ended, Some(RoundEnd::Elapsed));
        let boundary = timer.view().receipt;
        let hours = Duration::from_secs(10_800);
        assert_eq!(timer.observe(boundary, hours), Ok(Observation::Sampled));
        assert_eq!(timer.view().state, State::Finished);
        assert_eq!(
            timer.advance_round(boundary, hours, RoundPhase::Focus),
            Err(Rejection::NotAtRoundBoundary)
        );
        assert_eq!(
            timer.start_preset(boundary, hours, Preset::ShortBreak),
            Err(Rejection::NotReadyToStart)
        );
        timer
            .advance_round(boundary, hours, RoundPhase::Break)
            .unwrap();
        assert_eq!(timer.round().unwrap().phase, RoundPhase::Break);
        assert_eq!(
            timer.view().state,
            State::Running {
                remaining_seconds: 300
            }
        );
        assert_eq!(
            timer.advance_round(boundary, hours, RoundPhase::Break),
            Err(Rejection::StaleReceipt)
        );
        assert_eq!(
            timer.observe(timer.view().receipt, hours + ROUND_BREAK),
            Ok(Observation::Expired)
        );
        assert_eq!(timer.round().unwrap().phase, RoundPhase::Break);
        assert_eq!(timer.round().unwrap().ended, Some(RoundEnd::Elapsed));
        timer
            .advance_round(timer.view().receipt, hours + ROUND_BREAK, RoundPhase::Focus)
            .unwrap();
        assert_eq!(
            timer.view().state,
            State::Running {
                remaining_seconds: 1500
            }
        );
        assert_eq!(other.view().state, State::Ready);
        assert_eq!(other.round(), None);
    }

    #[test]
    fn paused_round_can_restart_or_end_early_and_stop_exits_rounds() {
        let mut timer = FocusTimer::new(NonZeroU64::new(1).unwrap());
        let elapsed = Duration::from_secs(30);
        assert_eq!(
            timer.end_round_early(timer.view().receipt, elapsed),
            Err(Rejection::NotInRounds)
        );
        timer
            .start_rounds(timer.view().receipt, Duration::ZERO)
            .unwrap();
        timer.pause(timer.view().receipt, elapsed).unwrap();
        let paused = timer.view().receipt;
        timer.restart_paused(paused, elapsed).unwrap();
        assert_eq!(
            timer.view().state,
            State::Running {
                remaining_seconds: 1500
            }
        );
        timer.pause(timer.view().receipt, elapsed).unwrap();
        timer
            .end_round_early(timer.view().receipt, elapsed)
            .unwrap();
        assert_eq!(timer.view().state, State::Finished);
        assert_eq!(timer.round().unwrap().ended, Some(RoundEnd::Early));
        timer.stop(timer.view().receipt, elapsed).unwrap();
        assert_eq!(timer.round(), None);
        assert_eq!(timer.view().state, State::Ready);
        timer
            .start_preset(timer.view().receipt, elapsed, Preset::Focus15)
            .unwrap();
        assert_eq!(timer.round(), None);
        assert_eq!(
            timer.view().state,
            State::Running {
                remaining_seconds: 900
            }
        );
    }

    #[test]
    fn one_shot_presets_do_not_replace_the_default_or_a_running_countdown() {
        for (preset, seconds) in [
            (Preset::ShortBreak, 300),
            (Preset::Focus15, 900),
            (Preset::DeepFocus, 3000),
        ] {
            let mut timer = FocusTimer::new(NonZeroU64::MIN);
            let started = Duration::from_secs(7);
            timer
                .start_preset(timer.view().receipt, started, preset)
                .unwrap();
            let running = timer.view();
            assert_eq!(
                running.state,
                State::Running {
                    remaining_seconds: seconds,
                }
            );
            assert_eq!(
                timer.start_preset(running.receipt, started, preset),
                Err(Rejection::NotReadyToStart)
            );
            timer
                .pause(running.receipt, started + Duration::from_millis(500))
                .unwrap();
            let paused = timer.view();
            assert_eq!(
                paused.state,
                State::Paused {
                    remaining_seconds: seconds,
                }
            );
            let resumed = started + Duration::from_secs(11);
            assert_eq!(
                timer.start_preset(paused.receipt, resumed, preset),
                Err(Rejection::NotReadyToStart)
            );
            timer.resume(paused.receipt, resumed).unwrap();
            let running = timer.view().receipt;
            let deadline = resumed + Duration::from_millis(seconds * 1000 - 500);
            assert_eq!(
                timer.observe(running, deadline - Duration::from_nanos(1)),
                Ok(Observation::Sampled)
            );
            assert_eq!(timer.observe(running, deadline), Ok(Observation::Expired));
            timer.stop(timer.view().receipt, deadline).unwrap();
            assert_eq!(timer.view().state, State::Ready);
            timer.start(timer.view().receipt, deadline).unwrap();
            assert_eq!(
                timer.view().state,
                State::Running {
                    remaining_seconds: 1500,
                }
            );
        }
    }

    #[test]
    fn pause_freezes_the_exact_press_remainder_and_resume_reuses_it() {
        let mut timer = FocusTimer::new(NonZeroU64::MIN);
        timer.start(timer.view().receipt, Duration::ZERO).unwrap();
        let running = timer.view().receipt;
        timer.observe(running, Duration::from_secs(10)).unwrap();
        timer.pause(running, Duration::from_millis(11_500)).unwrap();
        let paused = timer.view();
        assert_eq!(
            paused.state,
            State::Paused {
                remaining_seconds: 1489,
            }
        );
        assert_eq!(
            timer.observe(running, Duration::from_secs(20)),
            Err(Rejection::StaleReceipt)
        );
        assert_eq!(
            timer.pause(paused.receipt, Duration::from_secs(20)),
            Err(Rejection::NotRunning)
        );
        assert_eq!(
            timer.start(paused.receipt, Duration::from_secs(20)),
            Err(Rejection::NotReadyToStart)
        );
        let later = Duration::from_secs(9000);
        assert_eq!(
            timer.observe(paused.receipt, later),
            Ok(Observation::Sampled)
        );
        assert_eq!(timer.view(), paused);
        assert_eq!(
            timer.resume(paused.receipt, later - Duration::from_nanos(1)),
            Err(Rejection::ClockWentBackwards)
        );
        timer.resume(paused.receipt, later).unwrap();
        let resumed = timer.view();
        assert_eq!(
            resumed.state,
            State::Running {
                remaining_seconds: 1489,
            }
        );
        assert_eq!(
            timer.resume(resumed.receipt, later),
            Err(Rejection::NotPaused)
        );
        let deadline = later + Duration::from_millis(1_488_500);
        assert_eq!(
            timer.observe(resumed.receipt, deadline - Duration::from_nanos(1)),
            Ok(Observation::Sampled)
        );
        assert_eq!(
            timer.view().state,
            State::Running {
                remaining_seconds: 1
            }
        );
        assert_eq!(
            timer.observe(resumed.receipt, deadline),
            Ok(Observation::Expired)
        );
        assert_eq!(timer.view().state, State::Finished);
    }

    #[test]
    fn restart_uses_the_original_period_only_for_the_current_paused_owner() {
        for (preset, seconds) in [
            (None, 1500),
            (Some(Preset::ShortBreak), 300),
            (Some(Preset::Focus15), 900),
            (Some(Preset::DeepFocus), 3000),
        ] {
            let mut timer = FocusTimer::new(NonZeroU64::MIN);
            let ready = timer.view().receipt;
            let start = Duration::from_secs(11);
            let later = start + Duration::from_secs(10);
            assert_eq!(
                timer.restart_paused(ready, start),
                Err(Rejection::NotPaused)
            );
            match preset {
                Some(preset) => timer.start_preset(ready, start, preset).unwrap(),
                None => timer.start(ready, start).unwrap(),
            }
            let running = timer.view().receipt;
            timer.pause(running, later).unwrap();
            let paused = timer.view();
            assert_eq!(
                paused.state,
                State::Paused {
                    remaining_seconds: seconds - 10,
                }
            );
            let foreign = FocusTimer::new(NonZeroU64::new(2).unwrap()).view().receipt;
            assert_eq!(
                timer.restart_paused(foreign, later),
                Err(Rejection::StaleReceipt)
            );
            assert_eq!(
                timer.restart_paused(paused.receipt, Duration::MAX),
                Err(Rejection::DeadlineOverflow)
            );
            assert_eq!(timer.view(), paused);
            timer.restart_paused(paused.receipt, later).unwrap();
            let restarted = timer.view();
            assert_eq!(
                restarted.state,
                State::Running {
                    remaining_seconds: seconds,
                }
            );
            assert_eq!(
                timer.restart_paused(paused.receipt, later),
                Err(Rejection::StaleReceipt)
            );
            assert_eq!(
                timer.restart_paused(restarted.receipt, later),
                Err(Rejection::NotPaused)
            );
            let deadline = later + Duration::from_secs(seconds);
            assert_eq!(
                timer.observe(restarted.receipt, deadline),
                Ok(Observation::Expired)
            );
            let finished = timer.view();
            assert_eq!(
                timer.restart_paused(finished.receipt, deadline),
                Err(Rejection::NotPaused)
            );
            assert_eq!(timer.view(), finished);
            timer.stop(finished.receipt, deadline).unwrap();
            timer.start(timer.view().receipt, deadline).unwrap();
            assert_eq!(
                timer.view().state,
                State::Running {
                    remaining_seconds: 1500,
                }
            );
        }
    }

    #[test]
    fn late_pause_and_overflow_do_not_mutate_state_or_reset_the_timer() {
        let mut timer = FocusTimer::new(NonZeroU64::MIN);
        timer.start(timer.view().receipt, Duration::ZERO).unwrap();
        let running = timer.view();
        assert_eq!(
            timer.pause(running.receipt, FOCUS_DURATION),
            Err(Rejection::DeadlineReached)
        );
        assert_eq!(running, timer.view());
        timer
            .pause(running.receipt, Duration::from_secs(1))
            .unwrap();
        let paused = timer.view();
        assert_eq!(
            timer.resume(paused.receipt, Duration::MAX),
            Err(Rejection::DeadlineOverflow)
        );
        assert_eq!(timer.view(), paused);
        assert_eq!(
            timer.resume(
                FocusTimer::new(NonZeroU64::new(2).unwrap()).view().receipt,
                Duration::from_secs(2)
            ),
            Err(Rejection::StaleReceipt)
        );
        timer.stop(paused.receipt, Duration::from_secs(2)).unwrap();
        assert_eq!(timer.view().state, State::Ready);
    }

    #[test]
    fn pause_reserves_transitions_for_resume_expiry_and_reset() {
        let mut timer = FocusTimer::new(NonZeroU64::MIN);
        timer.receipt.revision = u64::MAX - 4;
        timer.start(timer.view().receipt, Duration::ZERO).unwrap();
        let running = timer.view();
        assert_eq!(
            timer.pause(running.receipt, Duration::from_secs(1)),
            Err(Rejection::RevisionExhausted),
        );
        assert_eq!(timer.view(), running);
        timer.receipt.revision -= 1;
        timer
            .pause(timer.view().receipt, Duration::from_secs(1))
            .unwrap();
        timer
            .resume(timer.view().receipt, Duration::from_secs(2))
            .unwrap();
        let deadline = FOCUS_DURATION + Duration::from_secs(1);
        assert_eq!(
            timer.observe(timer.view().receipt, deadline),
            Ok(Observation::Expired)
        );
        timer.stop(timer.view().receipt, deadline).unwrap();
        assert_eq!(timer.view().state, State::Ready);
    }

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
