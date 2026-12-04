//! A caller-timed confirmation state. This module never invokes an action.
use std::time::Duration;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PressResult {
    Ignored,
    Armed,
    Confirmed,
}

pub struct ConfirmationGate {
    window: Duration,
    armed_at: Option<Duration>,
    pressed: bool,
}

impl ConfirmationGate {
    pub fn new(window: Duration) -> Option<Self> {
        if window.is_zero() {
            return None;
        }
        Some(Self {
            window,
            armed_at: None,
            pressed: false,
        })
    }

    pub fn is_armed(&self, now: Duration) -> bool {
        self.armed_at
            .and_then(|since| now.checked_sub(since))
            .is_some_and(|elapsed| elapsed < self.window)
    }

    /// Call with a press event and its real repeat flag, not a synthesized click.
    /// Timestamps must use one monotonic clock.
    pub fn press(&mut self, now: Duration, is_repeat: bool) -> PressResult {
        if self.pressed || is_repeat {
            return PressResult::Ignored;
        }
        self.pressed = true;
        if self.is_armed(now) {
            self.armed_at = None;
            PressResult::Confirmed
        } else {
            self.armed_at = Some(now);
            PressResult::Armed
        }
    }

    pub fn release(&mut self) {
        self.pressed = false;
    }

    pub fn blur(&mut self) {
        self.pressed = false;
        self.armed_at = None;
    }
}
