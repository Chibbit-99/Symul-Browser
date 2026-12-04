//! Per-renderer crash reload policy. The caller owns scheduling and view lifetime.
use std::{collections::VecDeque, time::Duration};
const WINDOW_MS: u64 = 60_000;
// The seventh exit hits the cap; keeping only the latest seven preserves every delay.
const DELAYS_MS: [u64; 7] = [0, 0, 0, 4_000, 8_000, 16_000, 30_000];
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RendererExit {
    Clean,
    Unexpected,
}
/// A separate instance for each renderer, fed monotonic timestamps.
#[derive(Debug, Default)]
pub struct CrashReload {
    recent: VecDeque<u64>,
}
impl CrashReload {
    /// Clean or destroyed exits don't consume the budget. Recheck liveness on scheduled reload.
    pub fn record_exit(
        &mut self,
        now_ms: u64,
        reason: RendererExit,
        destroyed: bool,
    ) -> Option<Duration> {
        if reason == RendererExit::Clean || destroyed {
            return None;
        }
        self.recent
            .retain(|at| now_ms.saturating_sub(*at) < WINDOW_MS);
        if self.recent.len() == DELAYS_MS.len() {
            self.recent.pop_front();
        }
        self.recent.push_back(now_ms);
        Some(Duration::from_millis(DELAYS_MS[self.recent.len() - 1]))
    }
}
