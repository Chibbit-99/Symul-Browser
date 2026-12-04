//! Synchronous, display-only CEF session-history intake.
//! Kept out of the product until the dedicated native fixture verifies it.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use cef::*;
use symul_chrome::TabId;
use symul_library_model::tab_history::{MAX_POSITIONS, MAX_TITLE_BYTES, Scan, Snapshot, Visit};
use url::Url;

use super::{navigation::ACTIVE_VIEW_ID, site_receipt::Receipt};

const MAX_URL_BYTES: usize = 2_048;
const MAX_FRAME_TOKEN_BYTES: usize = 256;

pub(super) struct Intent {
    window: Window,
}

impl Intent {
    /// Only the owning native ButtonDelegate calls this, using its registered
    /// control as the expected identity. There is no renderer or command path.
    pub(super) fn from_button_press(actual: &Button, expected: &Button) -> Option<Self> {
        if currently_on(ThreadId::UI) == 0
            || !same_view(&View::from(actual), &View::from(expected))
            || actual.is_drawn() == 0
            || actual.is_attached() == 0
            || actual.is_enabled() == 0
        {
            return None;
        }
        let window = actual.window()?;
        active_window(&window).then_some(Self { window })
    }

    /// Re-resolve the expected active, not-closing TabId before and after the
    /// scan. The resolver checks the actual Tabs model and close state, not
    /// merely the visible view. Do not hold a Tabs borrow across this call.
    pub(super) fn capture(
        self,
        mut resolve: impl FnMut(&Window) -> Option<VerifiedOwner>,
    ) -> Option<Snapshot> {
        if !active_window(&self.window) {
            return None;
        }
        let before = resolve(&self.window)?;
        if !same_window(&self.window, &before.window) {
            return None;
        }
        let proof = verified_frame(&before.browser, None)?;
        let state = Rc::new(RefCell::new(Some(Capture {
            scan: Scan::default(),
            before_current: true,
            frame: proof.clone(),
        })));
        let interrupted = Rc::new(Cell::new(false));
        let mut visitor = HistoryVisitor::new(
            before.browser.clone(),
            Rc::clone(&state),
            Rc::clone(&interrupted),
        );
        let host = before.browser.host()?;
        // The pinned CEF invokes every callback in-stack when already on UI.
        // No partial, absent or late collection is accepted after this call.
        host.navigation_entries(Some(&mut visitor), 0);
        if interrupted.get() {
            return None;
        }
        let completed = state.try_borrow_mut().ok()?.take()?;
        drop(visitor);
        let snapshot = completed.scan.finish().ok()?;

        let after = resolve(&self.window)?;
        if !active_window(&self.window)
            || !before.matches(&after)
            || verified_frame(&after.browser, None)? != proof
        {
            return None;
        }
        Some(snapshot)
    }
}

/// A resolver may construct this only for its model's exact active TabId,
/// after verifying it is not closing. CEF attachment and receipt are checked
/// here as well. The revision must advance when the active page or tab changes.
pub(super) struct VerifiedOwner {
    window: Window,
    tab: TabId,
    view: BrowserView,
    browser: Browser,
    revision: u64,
}

impl VerifiedOwner {
    pub(super) fn read(
        window: &Window,
        tab: TabId,
        mounted: &BrowserView,
        revision: u64,
        receipt: &Receipt,
    ) -> Option<Self> {
        if !active_window(window)
            || revision == u64::MAX
            || mounted.is_valid() == 0
            || mounted.is_attached() == 0
            || mounted.is_drawn() == 0
            || mounted.runtime_style() != RuntimeStyle::ALLOY
            || !same_window(window, &mounted.window()?)
        {
            return None;
        }
        let projected = window.view_for_id(ACTIVE_VIEW_ID)?;
        if !same_view(&projected, &View::from(mounted)) {
            return None;
        }
        let browser = mounted.browser()?;
        let projected_browser = projected.as_browser_view()?.browser()?;
        if !same_browser(&browser, &projected_browser)
            || browser.is_loading() != 0
            || !receipt.matches_current(&browser)
        {
            return None;
        }
        Some(Self {
            window: window.clone(),
            tab,
            view: mounted.clone(),
            browser,
            revision,
        })
    }

    fn matches(&self, other: &Self) -> bool {
        self.tab == other.tab
            && self.revision == other.revision
            && same_window(&self.window, &other.window)
            && same_view(&View::from(&self.view), &View::from(&other.view))
            && same_browser(&self.browser, &other.browser)
    }
}

#[derive(Clone, PartialEq, Eq)]
struct CurrentFrame {
    token: String,
    completion: i64,
    status: i32,
}

struct Capture {
    scan: Scan,
    before_current: bool,
    frame: CurrentFrame,
}

impl Capture {
    fn position(
        &mut self,
        browser: &Browser,
        entry: Option<&NavigationEntry>,
        current: i32,
        index: i32,
        total: i32,
    ) -> Option<()> {
        let (index, total) = (usize::try_from(index).ok()?, usize::try_from(total).ok()?);
        if !matches!(current, 0 | 1) || total > MAX_POSITIONS || index >= total {
            return None;
        }
        let entry = entry?;
        let visit = if current == 1 {
            if verified_frame(browser, Some(entry))? != self.frame {
                return None;
            }
            self.before_current = false;
            None
        } else if self.before_current {
            prior_visit(entry)
        } else {
            // Establish completeness using forward indexes only.
            None
        };
        self.scan.observe(index, total, current == 1, visit).ok()
    }
}

wrap_navigation_entry_visitor! {
    struct HistoryVisitor {
        browser: Browser,
        state: Rc<RefCell<Option<Capture>>>,
        interrupted: Rc<Cell<bool>>,
    }

    impl NavigationEntryVisitor {
        fn visit(
            &self,
            entry: Option<&mut NavigationEntry>,
            current: i32,
            index: i32,
            total: i32,
        ) -> i32 {
            if currently_on(ThreadId::UI) == 0 {
                return 0;
            }
            let Ok(mut state) = self.state.try_borrow_mut() else {
                self.interrupted.set(true);
                return 0;
            };
            if state.as_mut().is_some_and(|scan| {
                scan.position(&self.browser, entry.as_deref(), current, index, total)
                    .is_some()
            }) {
                1
            } else {
                *state = None;
                0
            }
        }
    }
}

fn active_window(window: &Window) -> bool {
    currently_on(ThreadId::UI) != 0
        && window.is_valid() != 0
        && window.is_closed() == 0
        && window.is_active() != 0
}

fn same_view(left: &View, right: &View) -> bool {
    left.is_valid() != 0 && right.is_valid() != 0 && left.is_same(Some(&mut right.clone())) != 0
}

fn same_window(left: &Window, right: &Window) -> bool {
    same_view(&View::from(left), &View::from(right))
}

fn same_browser(left: &Browser, right: &Browser) -> bool {
    left.is_valid() != 0
        && right.is_valid() != 0
        && left.identifier() > 0
        && left.identifier() == right.identifier()
        && left.is_same(Some(&mut right.clone())) != 0
}

fn bounded_string(raw: &CefStringUserfree, max_bytes: usize) -> Option<String> {
    let data: Option<&sys::_cef_string_utf16_t> = raw.into();
    let data = data?;
    if data.length == 0 || data.length > max_bytes {
        return None;
    }
    let value = CefString::from(raw).to_string();
    (value.len() <= max_bytes && !value.contains('\u{fffd}')).then_some(value)
}

fn completed(entry: &NavigationEntry) -> Option<(i64, i32)> {
    if entry.is_valid() == 0 || entry.has_post_data() != 0 {
        return None;
    }
    let completion = entry.completion_time().val;
    let status = entry.http_status_code();
    (completion > 0 && (200..300).contains(&status) && !matches!(status, 204 | 205))
        .then_some((completion, status))
}

fn canonical_web_address(raw: &str) -> Option<Url> {
    if raw.contains('\\') || raw.chars().any(|ch| ch.is_control() || ch.is_whitespace()) {
        return None;
    }
    let parsed = Url::parse(raw).ok()?;
    (matches!(parsed.scheme(), "http" | "https")
        && parsed.has_host()
        && !parsed.authority().contains('@')
        && parsed.as_str() == raw)
        .then_some(parsed)
}

fn verified_frame(browser: &Browser, listed: Option<&NavigationEntry>) -> Option<CurrentFrame> {
    if currently_on(ThreadId::UI) == 0 || browser.is_valid() == 0 || browser.is_loading() != 0 {
        return None;
    }
    let frame = browser.main_frame()?;
    if frame.is_valid() == 0 || frame.is_main() == 0 {
        return None;
    }
    let token = bounded_string(&frame.identifier(), MAX_FRAME_TOKEN_BYTES)?;
    let frame_url = bounded_string(&frame.url(), MAX_URL_BYTES)?;
    canonical_web_address(&frame_url)?;
    let visible = browser.host()?.visible_navigation_entry()?;
    let (completion, status) = completed(&visible)?;
    if bounded_string(&visible.url(), MAX_URL_BYTES)? != frame_url {
        return None;
    }
    // Chromium's current index can be pending. Its visitor value must agree
    // with both this frame and the active host's completed visible entry.
    if let Some(listed) = listed
        && (completed(listed)? != (completion, status)
            || bounded_string(&listed.url(), MAX_URL_BYTES)? != frame_url)
    {
        return None;
    }
    Some(CurrentFrame {
        token,
        completion,
        status,
    })
}

fn prior_visit(entry: &NavigationEntry) -> Option<Visit> {
    completed(entry)?;
    let raw = bounded_string(&entry.url(), MAX_URL_BYTES)?;
    let parsed = canonical_web_address(&raw)?;
    let host = parsed.host_str()?;
    let title = bounded_string(&entry.title(), MAX_TITLE_BYTES).unwrap_or_default();
    Visit::new(host, &title)
}

#[cfg(test)]
mod tests {
    use super::*;

    type MakeIntent = fn(&Button, &Button) -> Option<Intent>;
    type ResolveOwner = fn(&Window) -> Option<VerifiedOwner>;
    type ReadOwner = fn(&Window, TabId, &BrowserView, u64, &Receipt) -> Option<VerifiedOwner>;
    type ReadSnapshot = fn(Intent, ResolveOwner) -> Option<Snapshot>;

    #[test]
    fn native_history_adapter_types_compile_without_capture() {
        let _: MakeIntent = Intent::from_button_press;
        let _: ReadOwner = VerifiedOwner::read;
        let _: ReadSnapshot = Intent::capture;
    }
}
