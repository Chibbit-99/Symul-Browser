//! Fail-closed, native notice for an active tab's provisional load failure.

use cef::*;

// Disposable fixture probe. Do not merge into production.
#[cfg(debug_assertions)]
thread_local! {
    static PROBE: std::cell::Cell<Option<(std::time::Instant, u8)>> =
        const { std::cell::Cell::new(None) };
}

pub(super) fn arm_probe(_request: Option<&Request>) {
    #[cfg(debug_assertions)]
    if PROBE.get().is_none()
        && std::env::var_os("SYMUL_STATUS_SMOKE_TRACE").is_some_and(|value| value == "1")
        && _request.is_some_and(|request| {
            let address = CefString::from(&request.url()).to_string();
            url::Url::parse(&address).is_ok_and(|url| {
                url.scheme() == "http"
                    && url.host_str() == Some("127.0.0.1")
                    && url.path() == "/symul-refused"
                    && url.query().is_none()
                    && url.fragment().is_none()
                    && !url.authority().contains('@')
            })
        })
    {
        PROBE.set(Some((std::time::Instant::now(), 32)));
        probe(format_args!("armed"));
    }
}

fn probe_open() -> bool {
    #[cfg(debug_assertions)]
    {
        PROBE.get().is_some_and(|(_, left)| left > 0)
    }
    #[cfg(not(debug_assertions))]
    {
        false
    }
}

pub(super) fn probe(_record: std::fmt::Arguments<'_>) {
    #[cfg(debug_assertions)]
    let _ = PROBE.try_with(|probe| {
        if let Some((start, left)) = probe.get()
            && left > 0
        {
            probe.set(Some((start, left - 1)));
            eprintln!(
                "symul-status-smoke +{}ms {_record}",
                start.elapsed().as_millis()
            );
        }
    });
}

const NOTICE_ID: i32 = 115;
const NOTICE: &str = "Page didn’t load";
const CHROMIUM_ERROR_PAGE: &str = "chrome-error://chromewebdata/";

#[derive(PartialEq, Eq)]
pub(super) struct MainFrame {
    id: String,
    address: String,
}

impl MainFrame {
    pub(super) fn read(frame: &Frame) -> Option<Self> {
        if frame.is_main() == 0 || frame.is_valid() == 0 {
            return None;
        }
        let id = CefString::from(&frame.identifier()).to_string();
        let address = CefString::from(&frame.url()).to_string();
        (!id.is_empty() && address.len() <= 8 * 1024).then_some(Self { id, address })
    }
}

fn is_web_address(address: &str) -> bool {
    address.len() <= 8 * 1024
        && !address.chars().any(char::is_control)
        && url::Url::parse(address).is_ok_and(|url| {
            matches!(url.scheme(), "http" | "https")
                && url.has_host()
                && !url.authority().contains('@')
        })
}

struct Attempt {
    address: String,
    prior: MainFrame,
    failure: Option<MainFrame>,
}

#[derive(Default)]
enum Cycle {
    #[default]
    Idle,
    Observing {
        loading: bool,
        attempt: Option<Attempt>,
    },
    // A second start (even for the exact same URL), a redirect, a commit,
    // or a foreground handoff into a running load can't be safely matched.
    Ambiguous,
}

struct ConfirmedFailure {
    address: String,
    frame: MainFrame,
    is_error_document: bool,
}

#[derive(Default)]
pub(super) struct PageStatus {
    cycle: Cycle,
    confirmed: Option<ConfirmedFailure>,
}

impl PageStatus {
    pub(super) fn reset(&mut self, loading: bool) {
        self.confirmed = None;
        self.cycle = if loading {
            Cycle::Ambiguous
        } else {
            Cycle::Idle
        };
    }

    pub(super) fn visible(&self) -> bool {
        self.confirmed.is_some()
    }

    fn retain_current_error(
        &mut self,
        phase: &'static str,
        current: Option<&MainFrame>,
        address: Option<&str>,
    ) {
        if let Some(confirmed) = self.confirmed.as_ref() {
            probe(format_args!(
                "retain phase={phase} confirmed=true error_document={} attempt_equal={} frame_id_equal={} frame_equal={}",
                confirmed.is_error_document,
                address.is_none_or(|address| address == confirmed.address),
                current.is_some_and(|current| current.id == confirmed.frame.id),
                current == Some(&confirmed.frame),
            ));
        }
        if self.confirmed.as_ref().is_some_and(|confirmed| {
            !confirmed.is_error_document
                || current != Some(&confirmed.frame)
                || address.is_some_and(|address| address != confirmed.address)
        }) {
            probe(format_args!("dropped phase={phase}"));
            self.confirmed = None;
        }
    }

    pub(super) fn before_browse(
        &mut self,
        redirect: bool,
        address: &str,
        prior: Option<MainFrame>,
    ) {
        // A previous confirmed Chromium error document is still on display
        // during an exact same-address retry. Keep that notice, but grant no
        // trust to the retry. This also applies to an explicit same-URL retry.
        probe(format_args!(
            "before redirect={redirect} confirmed={} prior_valid={}",
            self.visible(),
            prior.is_some(),
        ));
        if redirect {
            self.confirmed = None;
        } else {
            self.retain_current_error("before", prior.as_ref(), Some(address));
        }
        let loading = match self.cycle {
            Cycle::Idle => false,
            Cycle::Observing {
                loading,
                attempt: None,
            } => loading,
            _ => {
                self.cycle = Cycle::Ambiguous;
                return;
            }
        };
        self.cycle = match prior {
            Some(prior) if !redirect && is_web_address(address) => Cycle::Observing {
                loading,
                attempt: Some(Attempt {
                    address: address.to_owned(),
                    prior,
                    failure: None,
                }),
            },
            _ => Cycle::Ambiguous,
        };
    }

    pub(super) fn loading_started(&mut self, current: Option<&MainFrame>) {
        probe(format_args!(
            "busy confirmed={} current_valid={}",
            self.visible(),
            current.is_some()
        ));
        self.retain_current_error("busy", current, None);
        match &mut self.cycle {
            Cycle::Idle => {
                self.cycle = Cycle::Observing {
                    loading: true,
                    attempt: None,
                };
            }
            Cycle::Observing { loading, .. } if !*loading => *loading = true,
            _ => self.cycle = Cycle::Ambiguous,
        }
    }

    pub(super) fn failed(
        &mut self,
        aborted_or_unknown: bool,
        address: &str,
        reported: Option<MainFrame>,
        current: Option<MainFrame>,
    ) {
        probe(format_args!(
            "error confirmed={} aborted_or_none={aborted_or_unknown} reported_valid={} current_valid={}",
            self.visible(),
            reported.is_some(),
            current.is_some(),
        ));
        self.retain_current_error("error", current.as_ref(), Some(address));
        if let Some(confirmed) = self.confirmed.as_ref() {
            probe(format_args!(
                "reported frame_id_equal={} frame_equal={}",
                reported
                    .as_ref()
                    .is_some_and(|reported| reported.id == confirmed.frame.id),
                reported.as_ref() == Some(&confirmed.frame),
            ));
            if reported.as_ref() != Some(&confirmed.frame) {
                probe(format_args!("dropped phase=reported"));
                self.confirmed = None;
            }
        }
        let Cycle::Observing {
            loading: true,
            attempt: Some(attempt),
        } = &mut self.cycle
        else {
            // An unrelated or out-of-order error must never bless a new attempt.
            self.cycle = Cycle::Ambiguous;
            return;
        };
        if !aborted_or_unknown
            && attempt.address == address
            && attempt.failure.is_none()
            && let (Some(reported), Some(current)) = (reported, current)
            && reported.id == current.id
            && (current == attempt.prior
                || current.address == attempt.address
                || current.address == CHROMIUM_ERROR_PAGE)
        {
            attempt.failure = Some(current);
        } else {
            self.cycle = Cycle::Ambiguous;
        }
    }

    pub(super) fn loading_finished(&mut self, still_loading: bool, current: Option<MainFrame>) {
        let cycle = std::mem::take(&mut self.cycle);
        // A notice over a verified unchanged prior page is allowed once below,
        // but not retained across another load or recertified from an abort.
        self.retain_current_error("idle", current.as_ref(), None);
        if still_loading {
            self.cycle = Cycle::Ambiguous;
            return;
        }
        if let Cycle::Observing {
            loading: true,
            attempt:
                Some(Attempt {
                    address,
                    prior,
                    failure: Some(frame),
                }),
        } = cycle
            && current.as_ref() == Some(&frame)
        {
            let is_error_document = frame.address == CHROMIUM_ERROR_PAGE
                || (frame != prior && frame.address == address);
            probe(format_args!("publish error_document={is_error_document}"));
            self.confirmed = Some(ConfirmedFailure {
                address,
                frame,
                is_error_document,
            });
        }
        probe(format_args!(
            "settled confirmed={} current_valid={}",
            self.visible(),
            current.is_some()
        ));
    }
}

pub(super) fn attach(window: &Window) -> Option<()> {
    // Put the full-width notice fill on an ordinary Panel, the same native
    // paint surface as the tab strip. The inactive label only renders text.
    let row = panel_create(None)?;
    row.set_id(NOTICE_ID);
    row.set_background_color(0xff7a_251a);
    row.set_to_box_layout(Some(&BoxLayoutSettings {
        horizontal: 1,
        inside_border_insets: Insets {
            left: 16,
            ..Insets::default()
        },
        cross_axis_alignment: AxisAlignment::STRETCH,
        ..BoxLayoutSettings::default()
    }))?;

    let mut delegate = NoticeDelegate::new();
    let label = label_button_create(Some(&mut delegate), Some(&CefString::from(NOTICE)))?;
    label.set_accessible_name(Some(&CefString::from(NOTICE)));
    label.set_focusable(0);
    label.set_enabled(0);
    label.set_text_color(ButtonState::DISABLED, 0xffff_ffff);
    row.add_child_view(Some(&mut View::from(&label)));
    row.set_visible(0);
    window.add_child_view(Some(&mut View::from(&row)));
    Some(())
}

pub(super) fn show(window: &Window, visible: bool) {
    if let Some(view) = window.view_for_id(NOTICE_ID)
        && (view.is_visible() != 0) != visible
    {
        view.set_visible(i32::from(visible));
        window.layout();
        if !probe_open() {
            return;
        }
        let bounds = view.bounds_in_screen();
        let client = window.client_area_bounds_in_screen();
        let x = bounds.x.saturating_sub(client.x);
        let y = bounds.y.saturating_sub(client.y);
        let sample_w = 13_i32
            .min(x.saturating_add(bounds.width))
            .saturating_sub(5.max(x))
            .max(0);
        let sample_h = 129_i32
            .min(y.saturating_add(bounds.height))
            .saturating_sub(63.max(y))
            .max(0);
        probe(format_args!(
            "row requested={visible} visible={} drawn={} color_expected={} x={x} y={y} w={} h={} old_sample_area={}",
            view.is_visible() != 0,
            view.is_drawn() != 0,
            view.background_color() == 0xff7a_251a,
            bounds.width,
            bounds.height,
            sample_w * sample_h,
        ));
    }
    if visible && probe_open() && window.view_for_id(NOTICE_ID).is_none() {
        probe(format_args!("row requested=true found=false"));
    }
}

wrap_button_delegate! {
    struct NoticeDelegate {}

    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: 180, height: 26 }
        }
    }
    impl ButtonDelegate {}
}

#[cfg(test)]
mod tests {
    use super::*;

    const PRIOR: &str = "http://localhost/working";
    const FAILING: &str = "http://localhost/dropped";
    const NEWER: &str = "http://localhost/newer";

    fn frame(id: &str, address: &str) -> Option<MainFrame> {
        Some(MainFrame {
            id: id.to_owned(),
            address: address.to_owned(),
        })
    }

    fn begin(status: &mut PageStatus) {
        status.before_browse(false, FAILING, frame("original", PRIOR));
        status.loading_started(frame("original", PRIOR).as_ref());
    }

    fn fail(status: &mut PageStatus) {
        status.failed(
            false,
            FAILING,
            frame("error", CHROMIUM_ERROR_PAGE),
            frame("error", CHROMIUM_ERROR_PAGE),
        );
    }

    #[test]
    fn one_provisional_error_waits_for_unchanged_primary_and_confirmed_idle() {
        for loading_first in [false, true] {
            let mut status = PageStatus::default();
            if loading_first {
                status.loading_started(frame("original", PRIOR).as_ref());
                status.before_browse(false, FAILING, frame("original", PRIOR));
            } else {
                begin(&mut status);
            }
            fail(&mut status);
            assert!(!status.visible());
            status.loading_finished(false, frame("error", CHROMIUM_ERROR_PAGE));
            assert!(status.visible());
            status.before_browse(false, NEWER, frame("error", CHROMIUM_ERROR_PAGE));
            assert!(!status.visible());
        }
    }

    #[test]
    fn failure_can_leave_the_unchanged_prior_document_visible() {
        let mut status = PageStatus::default();
        begin(&mut status);
        status.failed(
            false,
            FAILING,
            frame("original", PRIOR),
            frame("original", PRIOR),
        );
        status.loading_finished(false, frame("original", PRIOR));
        assert!(status.visible());
    }

    #[test]
    fn a_still_loading_browser_or_newer_main_document_cannot_publish() {
        for (loading, live) in [
            (true, frame("error", CHROMIUM_ERROR_PAGE)),
            (false, frame("new", NEWER)),
            (false, None),
        ] {
            let mut status = PageStatus::default();
            begin(&mut status);
            fail(&mut status);
            status.loading_finished(loading, live);
            assert!(!status.visible());
        }
    }

    #[test]
    fn no_notice_for_duplicate_requests_redirects_aborts_or_a_wrong_primary() {
        for scenario in 0..6 {
            let mut status = PageStatus::default();
            begin(&mut status);
            match scenario {
                0 => {
                    status.before_browse(false, FAILING, frame("original", PRIOR));
                    fail(&mut status);
                }
                1 => {
                    status.before_browse(true, NEWER, frame("original", PRIOR));
                    fail(&mut status);
                }
                2 => status.failed(
                    true,
                    FAILING,
                    frame("original", PRIOR),
                    frame("original", PRIOR),
                ),
                3 => status.failed(
                    false,
                    NEWER,
                    frame("original", PRIOR),
                    frame("original", PRIOR),
                ),
                4 => status.failed(
                    false,
                    FAILING,
                    frame("other", PRIOR),
                    frame("original", PRIOR),
                ),
                _ => {
                    status.reset(true);
                    fail(&mut status);
                }
            }
            let live = if matches!(scenario, 2..=4) {
                frame("original", PRIOR)
            } else {
                frame("error", CHROMIUM_ERROR_PAGE)
            };
            status.loading_finished(false, live);
            assert!(!status.visible());
        }
    }

    #[test]
    fn tab_handoff_discards_even_a_completed_failure_and_does_not_replay() {
        let mut status = PageStatus::default();
        begin(&mut status);
        fail(&mut status);
        status.loading_finished(false, frame("error", CHROMIUM_ERROR_PAGE));
        assert!(status.visible());
        status.reset(true);
        fail(&mut status);
        status.loading_finished(false, frame("error", CHROMIUM_ERROR_PAGE));
        assert!(!status.visible());
        // A distinct attempt after a witnessed idle can recover.
        begin(&mut status);
        fail(&mut status);
        status.loading_finished(false, frame("error", CHROMIUM_ERROR_PAGE));
        assert!(status.visible());
    }

    fn confirmed_error(status: &mut PageStatus) {
        begin(status);
        // Locked CEF exposes this committed error page using the failed URL.
        status.failed(
            false,
            FAILING,
            frame("error", FAILING),
            frame("error", FAILING),
        );
        status.loading_finished(false, frame("error", FAILING));
        assert!(status.visible());
    }

    #[test]
    fn same_document_retry_retains_only_an_already_confirmed_notice() {
        for already_confirmed in [false, true] {
            let mut status = PageStatus::default();
            if already_confirmed {
                confirmed_error(&mut status);
            }
            // CEF's automatic reloads can emit outer loading before the
            // exact same destination, then abort without changing the document.
            for loading_first in [true, false] {
                if loading_first {
                    status.loading_started(frame("error", FAILING).as_ref());
                    status.before_browse(false, FAILING, frame("error", FAILING));
                } else {
                    status.before_browse(false, FAILING, frame("error", FAILING));
                    status.loading_started(frame("error", FAILING).as_ref());
                }
                assert_eq!(status.visible(), already_confirmed);
                status.failed(
                    true,
                    FAILING,
                    frame("error", FAILING),
                    frame("error", FAILING),
                );
                status.loading_finished(false, frame("error", FAILING));
                assert_eq!(status.visible(), already_confirmed);
            }
        }
    }

    #[test]
    fn a_different_target_document_commit_or_foreground_handoff_clears_the_notice() {
        for scenario in 0..5 {
            let mut status = PageStatus::default();
            confirmed_error(&mut status);
            match scenario {
                0 => status.before_browse(false, NEWER, frame("error", FAILING)),
                1 => status.loading_started(frame("other-frame", FAILING).as_ref()),
                2 => status.loading_finished(false, None),
                3 => status.before_browse(false, FAILING, frame("error", NEWER)),
                _ => status.reset(true),
            }
            assert!(!status.visible());
        }
    }

    #[test]
    fn an_error_over_an_unchanged_working_document_is_not_retained_on_retry() {
        let mut status = PageStatus::default();
        begin(&mut status);
        status.failed(
            false,
            FAILING,
            frame("original", PRIOR),
            frame("original", PRIOR),
        );
        status.loading_finished(false, frame("original", PRIOR));
        assert!(status.visible());
        status.loading_started(frame("original", PRIOR).as_ref());
        assert!(!status.visible());
    }

    #[test]
    fn untracked_and_credentialed_destinations_remain_neutral() {
        for candidate in [
            "http://user@localhost/dropped",
            "chrome://settings",
            "data:,fixture",
        ] {
            let mut status = PageStatus::default();
            status.before_browse(false, candidate, frame("original", PRIOR));
            status.loading_started(frame("original", PRIOR).as_ref());
            status.failed(
                false,
                candidate,
                frame("original", PRIOR),
                frame("original", PRIOR),
            );
            status.loading_finished(false, frame("original", PRIOR));
            assert!(!status.visible());
        }
    }
}
