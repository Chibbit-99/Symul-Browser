//! A native, explicit link command. Renderer popup requests never use this path.

use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
};

use cef::*;
use symul_chrome::TabId;
use url::Url;

use super::{navigation, tabs::Tabs};

const OPEN_LINK: i32 = 26_501; // Reserved CEF client menu ID range.
const OPEN_IMAGE: i32 = 26_502;
const MAX_LINK_BYTES: usize = 4096;
const MAX_SOURCE_BYTES: usize = 8192;

#[derive(Eq, PartialEq)]
struct Source {
    tab: TabId,
    browser: i32,
    generation: u64,
    frame: String,
    document: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum TargetKind {
    Link,
    Image,
}

impl TargetKind {
    fn id(self) -> i32 {
        match self {
            Self::Link => OPEN_LINK,
            Self::Image => OPEN_IMAGE,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Link => "Open link in a new tab",
            Self::Image => "Open image in a new tab",
        }
    }
}

#[derive(Eq, PartialEq)]
struct Intent {
    source: Source,
    kind: TargetKind,
    address: String,
}

#[derive(Default)]
struct Offer(Option<Intent>);

impl Offer {
    fn clear(&mut self, tab: TabId) {
        if self.0.as_ref().is_some_and(|offer| offer.source.tab == tab) {
            self.0 = None;
        }
    }

    fn confirm(&mut self, tab: TabId, current: Option<Intent>) -> Option<Intent> {
        if self.0.as_ref().is_none_or(|offer| offer.source.tab != tab) {
            return None;
        }
        self.0
            .take()
            .filter(|offer| Some(offer) == current.as_ref())
    }
}

#[derive(Default)]
pub(super) struct LinkMenu {
    offer: Rc<RefCell<Offer>>,
}

impl LinkMenu {
    pub(super) fn handler(&self, tabs: Weak<Tabs>, tab: TabId) -> ContextMenuHandler {
        NativeLinkMenu::new(tabs, tab, Rc::clone(&self.offer))
    }
}

fn valid_link(raw: &str) -> Option<&str> {
    if raw.len() > MAX_LINK_BYTES
        || raw.contains('\\')
        || raw.chars().any(|ch| ch.is_whitespace() || ch.is_control())
    {
        return None;
    }
    let after_scheme = raw
        .strip_prefix("https://")
        .or_else(|| raw.strip_prefix("http://"))?;
    let authority = after_scheme.split(['/', '?', '#']).next()?;
    if authority.is_empty() || authority.contains('@') {
        return None;
    }
    if raw.as_bytes().windows(3).any(|triplet| {
        triplet[0] == b'%'
            && hex(triplet[1])
                .zip(hex(triplet[2]))
                .is_some_and(|(high, low)| (high * 16 + low).is_ascii_control())
    }) {
        return None;
    }
    let url = Url::parse(raw).ok()?;
    // Keep precisely Chrome's filtered target. A second parser may reject
    // its spelling; it may never rewrite the path, host, or destination.
    (url.has_host() && url.as_str() == raw).then_some(raw)
}

fn hex(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn frame_identity(frame: &Frame) -> Option<(String, String)> {
    if frame.is_valid() == 0 || frame.is_main() == 0 {
        return None;
    }
    let id = CefString::from(&frame.identifier()).to_string();
    let url = CefString::from(&frame.url()).to_string();
    (!id.is_empty() && !url.is_empty() && url.len() <= MAX_SOURCE_BYTES).then_some((id, url))
}

fn live_source(tab: TabId, browser: &Browser, generation: u64) -> Option<Source> {
    if browser.is_valid() == 0 || browser.identifier() <= 0 || browser.is_loading() != 0 {
        return None;
    }
    let (frame, document) = frame_identity(&browser.main_frame()?)?;
    let entry = browser.host()?.visible_navigation_entry()?;
    let visible = CefString::from(&entry.url()).to_string();
    if entry.is_valid() == 0 || visible != document {
        return None;
    }
    Some(Source {
        tab,
        browser: browser.identifier(),
        generation,
        frame,
        document,
    })
}

fn normal_image_owner(tabs: &Tabs, browser: &Browser) -> bool {
    let Some((window, id)) = tabs.normal_window_source() else {
        return false;
    };
    let Some(actual) = navigation::window_for_browser(Some(&mut browser.clone())) else {
        return false;
    };
    id == browser.identifier() && actual.is_same(Some(&mut View::from(&window))) != 0
}

fn context_target<'a>(
    link: &'a str,
    image: &'a str,
    has_image: bool,
) -> Option<(TargetKind, &'a str)> {
    if !link.is_empty() {
        // Keep the old link command first and never fall back to the image of
        // an anchor whose target failed validation.
        return valid_link(link).map(|address| (TargetKind::Link, address));
    }
    if has_image {
        return valid_link(image).map(|address| (TargetKind::Image, address));
    }
    None
}

fn proposed(
    tabs: &Tabs,
    tab: TabId,
    callback_browser: &Browser,
    callback_frame: &Frame,
    params: &ContextMenuParams,
) -> Option<Intent> {
    if callback_browser.is_valid() == 0 || params.is_custom_menu() != 0 || params.is_editable() != 0
    {
        return None;
    }
    let (browser, generation) = tabs.link_menu_owner(tab)?;
    let actual = live_source(tab, &browser, generation)?;
    let (reported_frame, reported_document) = frame_identity(callback_frame)?;
    if callback_browser.identifier() != actual.browser
        || reported_frame != actual.frame
        || reported_document != actual.document
        || CefString::from(&params.page_url()).to_string() != actual.document
        || CefString::from(&params.frame_url()).to_string() != actual.document
    {
        return None;
    }
    let link = CefString::from(&params.link_url()).to_string();
    let mut image = String::new();
    if link.is_empty()
        && params.media_type() == ContextMenuMediaType::IMAGE
        && params.has_image_contents() != 0
    {
        // Pinned CEF GetTypeFlags derives LINK from the filtered URL.
        // Borrow only UTF-16 length metadata to veto a suppressed anchor;
        // never copy, decode, log or navigate the unfiltered target.
        let unfiltered = params.unfiltered_link_url();
        let metadata: Option<&cef::sys::_cef_string_utf16_t> = (&unfiltered).into();
        if metadata.is_some_and(|value| value.length != 0) {
            return None;
        }
        image = CefString::from(&params.source_url()).to_string();
    }
    let (kind, address) = context_target(&link, &image, !image.is_empty())?;
    if kind == TargetKind::Image
        && (callback_browser.is_same(Some(&mut browser.clone())) == 0
            || !normal_image_owner(tabs, &browser))
    {
        return None;
    }
    Some(Intent {
        source: actual,
        kind,
        address: address.to_owned(),
    })
}

wrap_context_menu_handler! {
    struct NativeLinkMenu {
        tabs: Weak<Tabs>,
        tab: TabId,
        offer: Rc<RefCell<Offer>>,
    }

    impl ContextMenuHandler {
        fn on_before_context_menu(
            &self,
            browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            params: Option<&mut ContextMenuParams>,
            model: Option<&mut MenuModel>,
        ) {
            self.offer.borrow_mut().clear(self.tab);
            if let (Some(tabs), Some(browser), Some(frame), Some(params), Some(model)) =
                (self.tabs.upgrade(), browser, frame, params, model)
                && let Some(offer) = proposed(&tabs, self.tab, browser, frame, params)
                && model.insert_item_at(
                    0,
                    offer.kind.id(),
                    Some(&CefString::from(offer.kind.label())),
                ) != 0
            {
                self.offer.borrow_mut().0 = Some(offer);
            }
        }

        fn on_context_menu_command(
            &self,
            browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            params: Option<&mut ContextMenuParams>,
            command_id: i32,
            _event_flags: EventFlags,
        ) -> i32 {
            if !matches!(command_id, OPEN_LINK | OPEN_IMAGE) {
                return 0;
            }
            let current = match (self.tabs.upgrade(), browser, frame, params) {
                (Some(tabs), Some(browser), Some(frame), Some(params)) => {
                    proposed(&tabs, self.tab, browser, frame, params)
                        .filter(|intent| intent.kind.id() == command_id)
                }
                _ => None,
            };
            let confirmed = self.offer.borrow_mut().confirm(self.tab, current);
            if let Some(intent) = confirmed {
                let mut task = OpenChosenLink::new(
                    self.tabs.clone(),
                    Rc::new(intent),
                    Rc::new(Cell::new(true)),
                );
                // Move tab creation past native menu teardown. A failed task
                // submission has no fallback and never navigates the source.
                let _ = post_task(ThreadId::UI, Some(&mut task));
            }
            // Always consume our reserved ID, even when validation denies it.
            1
        }

        fn on_context_menu_dismissed(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
        ) {
            self.offer.borrow_mut().clear(self.tab);
        }
    }
}

wrap_task! {
    struct OpenChosenLink {
        tabs: Weak<Tabs>,
        intent: Rc<Intent>,
        once: Rc<Cell<bool>>,
    }

    impl Task {
        fn execute(&self) {
            if !self.once.replace(false) {
                return;
            }
            let Some(tabs) = self.tabs.upgrade() else { return };
            let tab = self.intent.source.tab;
            let Some((mut browser, generation)) = tabs.link_menu_owner(tab) else { return };
            if live_source(tab, &browser, generation).as_ref() != Some(&self.intent.source) {
                return;
            }
            if self.intent.kind == TargetKind::Image && !normal_image_owner(&tabs, &browser) {
                return;
            }
            if let Some(window) = navigation::window_for_browser(Some(&mut browser)) {
                tabs.open_link_menu_target(&window, &self.intent.address);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use symul_chrome::Chrome;

    fn intent(tab: TabId) -> Intent {
        Intent {
            source: Source {
                tab,
                browser: 7,
                generation: 4,
                frame: "fixture-frame".into(),
                document: "http://localhost/source".into(),
            },
            kind: TargetKind::Link,
            address: "http://localhost/target".into(),
        }
    }

    #[test]
    fn only_exact_filtered_web_urls_are_accepted_without_rewrite() {
        for address in [
            "http://127.0.0.1:8000/link?q=%2B#anchor",
            "https://example.test/",
            "https://example.test/a%20b",
        ] {
            assert_eq!(valid_link(address), Some(address));
        }
        for address in [
            "https://example.test",
            "https://example.test/a/../b",
            "https://example.test/%2e%2e/b",
            "https://example.test/a%0Ab",
            "https://example.test/a b",
            "https://example.test\\b",
            "https://@example.test/",
            "https://name:secret@example.test/",
            "javascript:alert(1)",
            "data:text/html,fixture",
            "file:///tmp/fixture",
            "/relative",
        ] {
            assert!(valid_link(address).is_none());
        }
        let oversized = format!("https://example.test/{}", "x".repeat(MAX_LINK_BYTES));
        assert!(valid_link(&oversized).is_none());
    }

    #[test]
    fn loaded_standalone_image_has_a_distinct_exact_action() {
        let image = "http://127.0.0.1:4000/test.png?native=%2B";
        let link = "http://127.0.0.1:4000/link";
        assert_eq!(
            context_target("", image, true),
            Some((TargetKind::Image, image))
        );
        assert_eq!(
            context_target(link, image, true),
            Some((TargetKind::Link, link))
        );
        assert_eq!(context_target("", image, false), None);
        assert_eq!(context_target("javascript:void(0)", image, true), None);
        for forbidden in [
            "",
            "data:image/png;base64,a",
            "blob:https://example.test/a",
            "https://name:secret@example.test/a.png",
            "file:///tmp/a.png",
        ] {
            assert_eq!(context_target("", forbidden, true), None);
        }
    }

    #[test]
    fn only_native_selection_of_the_coherent_offer_can_take_it_once() {
        let mut chrome = Chrome::default();
        let tab = chrome.open_tab("source").unwrap();
        let other = chrome.open_tab("other").unwrap();
        let mut offer = Offer(Some(intent(tab)));
        assert!(offer.confirm(other, Some(intent(tab))).is_none());
        offer.clear(other);
        assert!(offer.confirm(tab, Some(intent(tab))).is_some());
        assert!(offer.confirm(tab, Some(intent(tab))).is_none());
        let mut dismissed = Offer(Some(intent(tab)));
        dismissed.clear(tab);
        assert!(dismissed.confirm(tab, Some(intent(tab))).is_none());
    }

    #[test]
    fn modified_target_document_generation_or_browser_revokes_the_offer() {
        let tab = Chrome::default().open_tab("source").unwrap();
        for scenario in 0..7 {
            let mut offer = Offer(Some(intent(tab)));
            let mut competing = intent(tab);
            let current = match scenario {
                0 => {
                    competing.source.generation += 1;
                    Some(competing)
                }
                1 => {
                    competing.source.document.push_str("/new");
                    Some(competing)
                }
                2 => {
                    competing.source.browser += 1;
                    Some(competing)
                }
                3 => {
                    competing.address.push_str("/new");
                    Some(competing)
                }
                4 => {
                    competing.source.frame.push_str("-new");
                    Some(competing)
                }
                5 => {
                    competing.kind = TargetKind::Image;
                    Some(competing)
                }
                _ => None,
            };
            assert!(offer.confirm(tab, current).is_none());
            assert!(offer.confirm(tab, Some(intent(tab))).is_none());
        }
    }
}
