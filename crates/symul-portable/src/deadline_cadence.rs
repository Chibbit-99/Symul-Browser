//! Host-driven periodic work. This module never schedules a timer or runs I/O.
use std::time::{Duration, Instant};

pub struct DeadlineCadence {
    period: Duration,
    next: Option<Instant>,
}

impl DeadlineCadence {
    /// Start a positive interval whose first deadline can be represented.
    pub fn start(now: Instant, period: Duration) -> Option<Self> {
        if period.is_zero() {
            return None;
        }
        Some(Self {
            period,
            next: Some(now.checked_add(period)?),
        })
    }

    pub fn next_delay(&self, now: Instant) -> Option<Duration> {
        self.next.map(|next| next.saturating_duration_since(now))
    }

    pub fn cancel(&mut self) {
        self.next = None;
    }

    /// Run one callback if due. A late tick re-anchors to now without replaying.
    /// If the next deadline overflows, this runs the current tick and then stops.
    pub fn on_timer<T>(&mut self, now: Instant, check: impl FnOnce() -> T) -> Option<T> {
        if now < self.next? {
            return None;
        }
        self.next = now.checked_add(self.period);
        Some(check())
    }
}
