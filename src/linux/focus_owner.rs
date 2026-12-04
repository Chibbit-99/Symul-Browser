//! An immediate, single-use focus request for an exact existing browser owner.

use cef::*;

use super::navigation::ACTIVE_VIEW_ID;

pub(super) struct CycleFocus {
    window: Window,
    target: BrowserView,
    browser: Browser,
}

impl CycleFocus {
    /// Only cycle from an active, focused web view. Native editors and other
    /// ineligible contexts can keep their existing focus handling.
    pub(super) fn prepare(window: &Window, target: &BrowserView) -> Option<Self> {
        if !active_ui_window(window) {
            return None;
        }
        let source = window.view_for_id(ACTIVE_VIEW_ID)?.as_browser_view()?;
        if source.is_drawn() == 0 || source.has_focus() == 0 {
            return None;
        }
        let mut source_browser = attached_browser(window, &source)?;
        // The target is still hidden before the model selects it. Focusability
        // is checked only after presentation because it depends on IsDrawn.
        let browser = attached_browser(window, target)?;
        if browser.identifier() == source_browser.identifier()
            || browser.is_same(Some(&mut source_browser)) != 0
        {
            return None;
        }
        Some(Self {
            window: window.clone(),
            target: target.clone(),
            browser,
        })
    }

    /// Run after selecting the target TabId and projecting it as the unique
    /// active view. Returns whether this exact native web view now has focus.
    /// No queued fallback, reactivation, or retry is performed here.
    pub(super) fn request(mut self, window: &Window) -> bool {
        if !active_ui_window(window)
            || !same_window(window, &self.window)
            || self.target.is_drawn() == 0
            || self.target.is_focusable() == 0
        {
            return false;
        }
        let Some(projected) = window.view_for_id(ACTIVE_VIEW_ID) else {
            return false;
        };
        if projected.is_same(Some(&mut View::from(&self.target))) == 0 {
            return false;
        }
        let Some(browser) = attached_browser(window, &self.target) else {
            return false;
        };
        if self.browser.is_valid() == 0
            || browser.identifier() != self.browser.identifier()
            || browser.is_same(Some(&mut self.browser)) == 0
        {
            return false;
        }
        if self.target.has_focus() == 0 {
            let Some(host) = browser.host() else {
                return false;
            };
            // Pinned Alloy Views calls the WebView focus synchronously when
            // BrowserHost::SetFocus is invoked on the CEF UI thread.
            host.set_focus(1);
        }
        self.target.has_focus() != 0
    }
}

fn active_ui_window(window: &Window) -> bool {
    currently_on(ThreadId::UI) != 0
        && window.is_valid() != 0
        && window.is_closed() == 0
        && window.is_active() != 0
}

fn same_window(left: &Window, right: &Window) -> bool {
    left.is_same(Some(&mut View::from(right))) != 0
}

fn attached_browser(window: &Window, view: &BrowserView) -> Option<Browser> {
    if view.is_valid() == 0
        || view.is_attached() == 0
        || view.runtime_style() != RuntimeStyle::ALLOY
    {
        return None;
    }
    if !same_window(window, &view.window()?) {
        return None;
    }
    let browser = view.browser()?;
    (browser.is_valid() != 0 && browser.identifier() > 0).then_some(browser)
}
