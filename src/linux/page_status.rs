//! Fail-closed, native notice for an active tab's provisional load failure.

use cef::*;

// Temporary synthetic fixture tracing; remove before merging this draft.
#[cfg(debug_assertions)]
thread_local! {
    static TRACE_REMAINING: std::cell::Cell<u8> = const { std::cell::Cell::new(0) };
}

pub(super) fn trace_start(_request: Option<&Request>) {
    #[cfg(debug_assertions)]
    if std::env::var_os("SYMUL_STATUS_SMOKE_TRACE").is_some_and(|value| value == "1")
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
        TRACE_REMAINING.set(24);
        trace(format_args!("fixture request observed"));
    }
}

pub(super) fn trace(_record: std::fmt::Arguments<'_>) {
    #[cfg(debug_assertions)]
    let _ = TRACE_REMAINING.try_with(|remaining| {
        if remaining.get() > 0 {
            remaining.set(remaining.get() - 1);
            eprintln!("symul-status-smoke {_record}");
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

#[derive(Default)]
pub(super) struct PageStatus {
    cycle: Cycle,
    visible: bool,
}

impl PageStatus {
    pub(super) fn reset(&mut self, loading: bool) {
        trace(format_args!("reset loading={loading}"));
        self.visible = false;
        self.cycle = if loading {
            Cycle::Ambiguous
        } else {
            Cycle::Idle
        };
    }

    fn cycle_stage(&self) -> &'static str {
        match &self.cycle {
            Cycle::Idle => "idle",
            Cycle::Observing { loading: false, .. } => "before-loading",
            Cycle::Observing {
                loading: true,
                attempt: None,
            } => "loading-unbound",
            Cycle::Observing {
                loading: true,
                attempt: Some(attempt),
            } => {
                if attempt.failure.is_some() {
                    "failed-pending-idle"
                } else {
                    "loading-bound"
                }
            }
            Cycle::Ambiguous => "ambiguous",
        }
    }

    pub(super) fn visible(&self) -> bool {
        self.visible
    }

    pub(super) fn before_browse(
        &mut self,
        redirect: bool,
        address: &str,
        prior: Option<MainFrame>,
    ) {
        trace(format_args!(
            "before redirect={redirect} validated_prior={} prior_cycle={}",
            prior.is_some(),
            self.cycle_stage(),
        ));
        self.visible = false;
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

    pub(super) fn loading_started(&mut self) {
        trace(format_args!("started prior_cycle={}", self.cycle_stage()));
        self.visible = false;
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
        trace(format_args!(
            "error prior_cycle={} aborted_or_unknown={aborted_or_unknown} reported_valid={} current_valid={}",
            self.cycle_stage(),
            reported.is_some(),
            current.is_some(),
        ));
        let Cycle::Observing {
            loading: true,
            attempt: Some(attempt),
        } = &mut self.cycle
        else {
            // An unrelated or out-of-order error must never bless a new attempt.
            self.reset(true);
            return;
        };
        trace(format_args!(
            "error_match request={} same_frame={} prior_document={} failed_document={} internal_document={}",
            attempt.address == address,
            reported
                .as_ref()
                .zip(current.as_ref())
                .is_some_and(|(a, b)| a.id == b.id),
            current.as_ref() == Some(&attempt.prior),
            current
                .as_ref()
                .is_some_and(|frame| frame.address == attempt.address),
            current
                .as_ref()
                .is_some_and(|frame| frame.address == CHROMIUM_ERROR_PAGE),
        ));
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
            self.reset(true);
        }
    }

    pub(super) fn loading_finished(&mut self, still_loading: bool, current: Option<MainFrame>) {
        trace(format_args!(
            "finished prior_cycle={} actual_loading={still_loading} current_valid={}",
            self.cycle_stage(),
            current.is_some(),
        ));
        let cycle = std::mem::take(&mut self.cycle);
        self.visible = !still_loading
            && current.is_some()
            && matches!(cycle, Cycle::Observing {
                loading: true,
                attempt: Some(Attempt { failure: Some(failed), .. }),
            } if current.as_ref() == Some(&failed));
        trace(format_args!("finished verdict={}", self.visible));
        if still_loading {
            self.cycle = Cycle::Ambiguous;
        }
    }
}

pub(super) fn attach(window: &Window) -> Option<()> {
    let mut delegate = NoticeDelegate::new();
    let label = label_button_create(Some(&mut delegate), Some(&CefString::from(NOTICE)))?;
    label.set_id(NOTICE_ID);
    label.set_accessible_name(Some(&CefString::from(NOTICE)));
    label.set_focusable(0);
    label.set_enabled(0);
    label.set_text_color(ButtonState::DISABLED, 0xffff_ffff);
    label.set_background_color(0xff7a_251a);
    label.set_visible(0);
    window.add_child_view(Some(&mut View::from(&label)));
    Some(())
}

pub(super) fn show(window: &Window, visible: bool) {
    if let Some(view) = window.view_for_id(NOTICE_ID)
        && (view.is_visible() != 0) != visible
    {
        view.set_visible(i32::from(visible));
        window.layout();
    }
    if visible {
        let native_view = window.view_for_id(NOTICE_ID);
        trace(format_args!(
            "native view_present={} visible={} laid_out={}",
            native_view.is_some(),
            native_view
                .as_ref()
                .is_some_and(|view| view.is_visible() != 0),
            native_view
                .as_ref()
                .is_some_and(|view| view.bounds().height >= 20),
        ));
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
        status.loading_started();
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
                status.loading_started();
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

    #[test]
    fn untracked_and_credentialed_destinations_remain_neutral() {
        for candidate in [
            "http://user@localhost/dropped",
            "chrome://settings",
            "data:,fixture",
        ] {
            let mut status = PageStatus::default();
            status.before_browse(false, candidate, frame("original", PRIOR));
            status.loading_started();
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
