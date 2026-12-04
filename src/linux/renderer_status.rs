//! Local per-tab renderer-loss receipt. Never starts a navigation.

use cef::{Browser, CefString, Frame, ImplBrowser, ImplFrame};
use url::Url;

const MAX_ADDRESS_BYTES: usize = 8 * 1024;

#[derive(PartialEq, Eq)]
pub(super) struct RecoveryFrame {
    id: String,
    address: String,
}

impl RecoveryFrame {
    fn new(id: String, address: &str) -> Option<Self> {
        if id.is_empty()
            || id.len() > 256
            || address.len() > MAX_ADDRESS_BYTES
            || address.chars().any(char::is_control)
        {
            return None;
        }
        let url = Url::parse(address).ok()?;
        if !matches!(url.scheme(), "http" | "https")
            || !url.has_host()
            || url.authority().contains('@')
            || url.as_str().len() > MAX_ADDRESS_BYTES
        {
            return None;
        }
        Some(Self {
            id,
            address: url.to_string(),
        })
    }

    fn read(frame: &Frame) -> Option<Self> {
        if frame.is_valid() == 0 || frame.is_main() == 0 {
            return None;
        }
        Self::new(
            CefString::from(&frame.identifier()).to_string(),
            &CefString::from(&frame.url()).to_string(),
        )
    }

    pub(super) fn current(browser: &Browser, reported: &Frame) -> Option<Self> {
        let reported = Self::read(reported)?;
        let current = Self::read(&browser.main_frame()?)?;
        (reported == current).then_some(current)
    }
}

#[derive(Default)]
pub(super) struct RendererStatus {
    lost: bool,
    recovery: Option<RecoveryFrame>,
}

impl RendererStatus {
    pub(super) fn failed(&self) -> bool {
        self.lost
    }

    pub(super) fn renderer_gone(&mut self) {
        self.lost = true;
        self.interrupt_recovery();
    }

    pub(super) fn interrupt_recovery(&mut self) {
        self.recovery = None;
    }

    pub(super) fn committed(&mut self, current: Option<RecoveryFrame>) {
        if self.lost {
            self.recovery = current;
        }
    }

    pub(super) fn finished(&mut self, current: Option<RecoveryFrame>, http_status: i32) {
        let recovery = self.recovery.take();
        if matches!(http_status, 200..=203 | 206..=299)
            && let (Some(committed), Some(finished)) = (recovery, current)
            && committed == finished
        {
            self.lost = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: &str = "https://example.test/recovery?exact=1";

    fn frame(id: &str, address: &str) -> Option<RecoveryFrame> {
        RecoveryFrame::new(id.to_owned(), address)
    }

    #[test]
    fn only_an_exact_post_loss_commit_and_http_completion_clear_the_notice() {
        let mut state = RendererStatus::default();
        state.committed(frame("old", PAGE));
        state.renderer_gone();
        state.finished(frame("old", PAGE), 200);
        assert!(state.failed());

        state.committed(frame("primary", PAGE));
        state.finished(frame("wrong", PAGE), 200);
        assert!(state.failed());
        state.committed(frame("primary", PAGE));
        state.finished(
            frame("primary", "https://example.test/recovery?exact=2"),
            200,
        );
        assert!(state.failed());

        state.committed(frame("primary", PAGE));
        assert!(state.failed());
        state.finished(frame("primary", PAGE), 200);
        assert!(!state.failed());
    }

    #[test]
    fn interrupted_failed_no_content_and_bfcache_loads_cannot_clear_a_loss() {
        let mut state = RendererStatus::default();
        state.renderer_gone();
        state.committed(frame("primary", PAGE));
        state.interrupt_recovery();
        state.finished(frame("primary", PAGE), 200);
        assert!(state.failed());
        state.committed(frame("primary", PAGE));
        state.renderer_gone();
        state.finished(frame("primary", PAGE), 200);
        assert!(state.failed());

        for code in [-3, 0, 204, 205, 404, 503] {
            state.committed(frame("primary", PAGE));
            state.finished(frame("primary", PAGE), code);
            assert!(state.failed());
        }
        state.finished(frame("primary", PAGE), 200);
        assert!(state.failed());
    }

    #[test]
    fn tab_latches_are_independent_and_reject_unsupported_or_over_limit_frames() {
        let mut lost = RendererStatus::default();
        let healthy = RendererStatus::default();
        lost.renderer_gone();
        assert!(!healthy.failed());

        let too_long = format!("https://example.test/{}", "a".repeat(MAX_ADDRESS_BYTES));
        for address in [
            "data:text/html,Start",
            "chrome-error://chromewebdata/",
            "https://user:secret@example.test/",
            "https://example.test/control\ncharacter",
            &too_long,
        ] {
            assert!(frame("primary", address).is_none());
            lost.committed(frame("primary", address));
            lost.finished(frame("primary", address), 200);
            assert!(lost.failed());
        }
        assert!(frame("", PAGE).is_none());
    }
}
