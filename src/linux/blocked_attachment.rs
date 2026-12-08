//! Observation-only notice for the attached Alloy default.
//! There is no download target selection, continuation, or download action.

use std::{
    cell::Cell,
    rc::{Rc, Weak},
};

use cef::*;
use symul_chrome::TabId;

use super::{navigation, tabs::Tabs};

const NOTICE_ID: i32 = 122;
const NOTICE: &str = "Attachment not saved";
const NOTICE_BACKGROUND: u32 = 0xff263b59;

#[derive(Clone, Copy, PartialEq, Eq)]
struct Owner {
    tab: TabId,
    browser: i32,
    generation: u64,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Receipt {
    #[default]
    Idle,
    Waiting {
        owner: Owner,
        item: u32,
    },
    Visible(Owner),
    Quiet(Owner),
}

#[derive(Clone, Copy)]
enum Terminal {
    DefaultCancellation,
    Other,
}

impl Receipt {
    fn owns(self, owner: Owner) -> bool {
        match self {
            Self::Idle => false,
            Self::Waiting { owner: known, .. } | Self::Visible(known) | Self::Quiet(known) => {
                known == owner
            }
        }
    }

    fn begin(self, owner: Owner, item: u32) -> Self {
        if item == 0 || self.owns(owner) {
            self
        } else {
            Self::Waiting { owner, item }
        }
    }

    fn finish(self, owner: Owner, item: u32, terminal: Terminal) -> Self {
        if self != (Self::Waiting { owner, item }) {
            return self;
        }
        match terminal {
            Terminal::DefaultCancellation => Self::Visible(owner),
            Terminal::Other => Self::Quiet(owner),
        }
    }
}

#[derive(Default)]
pub(super) struct BlockedAttachment {
    receipt: Rc<Cell<Receipt>>,
}

impl BlockedAttachment {
    pub(super) fn handler(&self, tabs: Weak<Tabs>, tab: TabId) -> DownloadHandler {
        ObserveAttachment::new(tabs, tab, Rc::clone(&self.receipt))
    }

    pub(super) fn clear(&self, window: Option<&Window>) {
        self.receipt.set(Receipt::Idle);
        if let Some(window) = window {
            show(window, false);
        }
    }

    /// Only the known current owner may paint, and an existing navigation
    /// failure notice always takes precedence.
    pub(super) fn render(
        &self,
        window: &Window,
        active: Option<TabId>,
        generation: u64,
        page_failed: bool,
    ) {
        let visible = !page_failed
            && window_usable(window)
            && window.is_active() != 0
            && matches!(self.receipt.get(), Receipt::Visible(owner)
                if active == Some(owner.tab) && generation == owner.generation
                    && mounted(window).is_some_and(|browser| browser.identifier() == owner.browser));
        show(window, visible);
    }
}

fn window_usable(window: &Window) -> bool {
    currently_on(ThreadId::UI) != 0 && window.is_valid() != 0 && window.is_closed() == 0
}

fn mounted(window: &Window) -> Option<Browser> {
    let view = window
        .view_for_id(navigation::ACTIVE_VIEW_ID)?
        .as_browser_view()?;
    if view.is_valid() == 0
        || view.is_attached() == 0
        || view.is_drawn() == 0
        || view.runtime_style() != RuntimeStyle::ALLOY
        || View::from(&view.window()?).is_same(Some(&mut View::from(window))) == 0
    {
        return None;
    }
    let browser = view.browser()?;
    (browser.is_valid() != 0 && browser.identifier() > 0).then_some(browser)
}

fn callback_owner(tabs: &Tabs, tab: TabId, reported: &Browser) -> Option<(Owner, Window)> {
    if currently_on(ThreadId::UI) == 0 || reported.is_valid() == 0 || reported.identifier() <= 0 {
        return None;
    }
    let (mut owner, generation) = tabs.attachment_owner(tab)?;
    if generation == u64::MAX
        || owner.is_valid() == 0
        || owner.identifier() != reported.identifier()
        || reported.is_same(Some(&mut owner)) == 0
    {
        return None;
    }
    let window = navigation::window_for_browser(Some(&mut owner))?;
    if !window_usable(&window) || window.is_active() == 0 {
        return None;
    }
    let mut active = mounted(&window)?;
    if active.identifier() != reported.identifier() || reported.is_same(Some(&mut active)) == 0 {
        return None;
    }
    Some((
        Owner {
            tab,
            browser: reported.identifier(),
            generation,
        },
        window,
    ))
}

wrap_download_handler! {
    struct ObserveAttachment {
        tabs: Weak<Tabs>,
        tab: TabId,
        receipt: Rc<Cell<Receipt>>,
    }

    impl DownloadHandler {
        fn can_download(
            &self,
            _browser: Option<&mut Browser>,
            _url: Option<&CefString>,
            _request_method: Option<&CefString>,
        ) -> i32 {
            // Preserve CEF's no-handler pre-target behavior. The generated
            // Rust trait default is zero, unlike CEF's C++ default.
            1
        }

        fn on_before_download(
            &self,
            browser: Option<&mut Browser>,
            item: Option<&mut DownloadItem>,
            _suggested_name: Option<&CefString>,
            _callback: Option<&mut BeforeDownloadCallback>,
        ) -> i32 {
            if currently_on(ThreadId::UI) != 0
                && let (Some(tabs), Some(browser), Some(item)) = (self.tabs.upgrade(), browser, item)
                && item.is_valid() != 0
                && item.is_in_progress() != 0
                && let Some((owner, window)) = callback_owner(&tabs, self.tab, browser)
            {
                let before = self.receipt.get();
                let after = before.begin(owner, item.id());
                if before != after {
                    self.receipt.set(after);
                    tabs.refresh_attachment_notice(&window);
                }
            }
            // Never touch the continuation. Attached Alloy still cancels.
            0
        }

        fn on_download_updated(
            &self,
            browser: Option<&mut Browser>,
            item: Option<&mut DownloadItem>,
            _callback: Option<&mut DownloadItemCallback>,
        ) {
            if currently_on(ThreadId::UI) == 0 {
                return;
            }
            let (Some(tabs), Some(browser), Some(item)) = (self.tabs.upgrade(), browser, item)
            else {
                return;
            };
            if item.is_valid() == 0 || item.is_in_progress() != 0 {
                return;
            }
            let terminal = if item.is_canceled() != 0
                && item.interrupt_reason() == DownloadInterruptReason::USER_CANCELED
            {
                Terminal::DefaultCancellation
            } else if item.is_canceled() != 0
                || item.is_interrupted() != 0
                || item.is_complete() != 0
            {
                Terminal::Other
            } else {
                return;
            };
            let Some((owner, window)) = callback_owner(&tabs, self.tab, browser) else {
                return;
            };
            let before = self.receipt.get();
            let after = before.finish(owner, item.id(), terminal);
            if before != after {
                self.receipt.set(after);
                if after == Receipt::Visible(owner) {
                    tabs.record_attachment_not_saved(&window, owner.tab, owner.browser);
                }
                tabs.refresh_attachment_notice(&window);
            }
        }
    }
}

pub(super) fn attach(window: &Window) -> Option<()> {
    if !window_usable(window) || window.view_for_id(NOTICE_ID).is_some() {
        return None;
    }
    let mut theme = AttachmentTheme::new();
    let row = panel_create(Some(&mut theme))?;
    row.set_id(NOTICE_ID);
    row.set_to_box_layout(Some(&BoxLayoutSettings {
        horizontal: 1,
        inside_border_insets: Insets {
            left: 16,
            ..Insets::default()
        },
        cross_axis_alignment: AxisAlignment::STRETCH,
        ..BoxLayoutSettings::default()
    }))?;
    let mut delegate = AttachmentLabel::new();
    let text = CefString::from(NOTICE);
    let label = label_button_create(Some(&mut delegate), Some(&text))?;
    label.set_accessible_name(Some(&text));
    label.set_focusable(0);
    label.set_enabled(0);
    label.set_text_color(ButtonState::DISABLED, 0xffff_ffff);
    row.add_child_view(Some(&mut View::from(&label)));
    row.set_visible(0);
    window.add_child_view(Some(&mut View::from(&row)));
    Some(())
}

fn show(window: &Window, visible: bool) {
    if !window_usable(window) {
        return;
    }
    if let Some(view) = window.view_for_id(NOTICE_ID)
        && view.is_valid() != 0
        && (view.is_visible() != 0) != visible
    {
        view.set_visible(i32::from(visible));
        if visible {
            view.set_background_color(NOTICE_BACKGROUND);
        }
        window.layout();
    }
}

wrap_panel_delegate! {
    struct AttachmentTheme {}

    impl ViewDelegate {
        fn on_theme_changed(&self, view: Option<&mut View>) {
            if let Some(view) = view {
                view.set_background_color(NOTICE_BACKGROUND);
            }
        }
    }

    impl PanelDelegate {}
}

wrap_button_delegate! {
    struct AttachmentLabel {}

    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size {
                width: 210,
                height: 26,
            }
        }
    }

    impl ButtonDelegate {}
}

#[cfg(test)]
mod tests {
    use super::*;
    use symul_chrome::Chrome;

    fn owner() -> Owner {
        let mut tabs = Chrome::default();
        Owner {
            tab: tabs.open_tab("").unwrap(),
            browser: 7,
            generation: 11,
        }
    }

    #[test]
    fn only_the_first_item_under_exact_owner_can_show_terminal_cancellation() {
        let owner = owner();
        let waiting = Receipt::Idle.begin(owner, 87);
        let stale = Owner {
            generation: 10,
            ..owner
        };
        assert!(waiting.begin(owner, 91) == waiting);
        assert!(waiting.finish(owner, 91, Terminal::DefaultCancellation) == waiting);
        assert!(waiting.finish(stale, 87, Terminal::DefaultCancellation) == waiting);
        let shown = waiting.finish(owner, 87, Terminal::DefaultCancellation);
        assert!(shown == Receipt::Visible(owner));
        assert!(shown.begin(owner, 91) == shown);
        assert!(shown.finish(owner, 87, Terminal::DefaultCancellation) == shown);
    }

    #[test]
    fn unsolicited_updates_and_non_cancelled_terminals_cannot_show() {
        let owner = owner();
        let idle = Receipt::Idle;
        assert!(idle.begin(owner, 0) == idle);
        assert!(idle.finish(owner, 87, Terminal::DefaultCancellation) == idle);
        let quiet = idle.begin(owner, 87).finish(owner, 87, Terminal::Other);
        assert!(quiet == Receipt::Quiet(owner));
        assert!(quiet.begin(owner, 91) == quiet);
        let fresh = Owner {
            generation: 12,
            ..owner
        };
        let next = quiet.begin(fresh, 91);
        assert!(next.finish(owner, 87, Terminal::DefaultCancellation) == next);
        assert!(next.finish(fresh, 91, Terminal::DefaultCancellation) == Receipt::Visible(fresh));
    }
}
