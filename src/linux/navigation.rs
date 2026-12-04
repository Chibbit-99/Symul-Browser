//! Native controls for the visible Symul browser tab.

use cef::*;
use symul::launch;
use url::Url;

pub(super) const ACTIVE_VIEW_ID: i32 = 101;
const ADDRESS: i32 = 102;
const BACK: i32 = 103;
const FORWARD: i32 = 104;
const RELOAD: i32 = 105;
pub(super) const FOCUS_ADDRESS: i32 = 106;
const HOME: i32 = 107;

const KEY_ENTER: i32 = 13;
const KEY_ESCAPE: i32 = 27;
const KEY_L: i32 = 76;
const MAX_ADDRESS_BYTES: usize = 16 * 1024;

pub(super) fn toolbar(window: &Window) -> Option<Panel> {
    let toolbar = panel_create(None)?;
    let mut address_delegate = AddressEditor::new();
    let address = textfield_create(Some(&mut address_delegate))?;
    address.set_id(ADDRESS);
    address.set_accessible_name(Some(&CefString::from("Address")));
    address.set_placeholder_text(Some(&CefString::from("Enter a web address")));

    let row = toolbar.set_to_box_layout(Some(&BoxLayoutSettings {
        horizontal: 1,
        between_child_spacing: 6,
        inside_border_insets: Insets {
            top: 6,
            left: 8,
            bottom: 6,
            right: 8,
        },
        cross_axis_alignment: AxisAlignment::STRETCH,
        ..BoxLayoutSettings::default()
    }))?;

    for (id, title) in [
        (BACK, "Back"),
        (FORWARD, "Forward"),
        (RELOAD, LoadAction::Reload.label()),
        (HOME, "Home"),
    ] {
        let mut delegate = NavigationButton::new();
        let button = label_button_create(Some(&mut delegate), Some(&CefString::from(title)))?;
        button.set_id(id);
        button.set_enabled(0);
        toolbar.add_child_view(Some(&mut View::from(&button)));
    }
    let mut field = View::from(&address);
    toolbar.add_child_view(Some(&mut field));
    row.set_flex_for_view(Some(&mut field), 1);

    window.set_accelerator(FOCUS_ADDRESS, KEY_L, 0, 1, 0, 1);
    Some(toolbar)
}

pub(super) fn synchronize(window: &Window) {
    let Some(field) = address_field(window) else {
        return;
    };
    if let Some(browser) = active_browser(window) {
        sync_address(&field, &browser);
        sync_buttons(
            window,
            browser.can_go_back(),
            browser.can_go_forward(),
            Some(browser.is_loading() != 0),
        );
    } else {
        set_address(&field, "");
        sync_buttons(window, 0, 0, None);
    }
}

pub(super) fn focus_address(window: &Window) -> bool {
    let Some(field) = address_field(window) else {
        return false;
    };
    field.request_focus();
    field.select_all(0);
    true
}

pub(super) fn address_changed(
    browser: Option<&mut Browser>,
    frame: Option<&mut Frame>,
    url: Option<&CefString>,
) {
    if !frame.is_some_and(|frame| frame.is_main() != 0) {
        return;
    }
    let Some(window) = window_for_browser(browser) else {
        return;
    };
    let Some(field) = address_field(&window) else {
        return;
    };
    if field.has_focus() == 0 {
        let url = url.map(ToString::to_string).unwrap_or_default();
        set_address(&field, &visible_address(&url));
    }
}

pub(super) fn loading_changed(browser: Option<&mut Browser>, can_back: i32, can_forward: i32) {
    let Some(browser) = browser else {
        return;
    };
    let id = browser.identifier();
    let Some(window) = window_for_browser(Some(browser)) else {
        return;
    };
    let Some(active) = active_browser(&window).filter(|active| active.identifier() == id) else {
        return;
    };
    let loading = active.is_loading() != 0;
    sync_buttons(&window, can_back, can_forward, Some(loading));
}

pub(super) fn window_for_browser(browser: Option<&mut Browser>) -> Option<Window> {
    browser_view_get_for_browser(browser)?.window()
}

fn address_field(window: &Window) -> Option<Textfield> {
    window.view_for_id(ADDRESS)?.as_textfield()
}

fn content_view(window: &Window) -> Option<BrowserView> {
    window.view_for_id(ACTIVE_VIEW_ID)?.as_browser_view()
}

fn active_browser(window: &Window) -> Option<Browser> {
    content_view(window)?
        .browser()
        .filter(|browser| browser.is_valid() != 0)
}

fn sync_buttons(window: &Window, can_back: i32, can_forward: i32, loading: Option<bool>) {
    for (id, enabled) in [
        (BACK, can_back),
        (FORWARD, can_forward),
        (HOME, i32::from(loading.is_some())),
    ] {
        if let Some(button) = window.view_for_id(id) {
            button.set_enabled(enabled);
        }
    }
    if let Some(button) = window
        .view_for_id(RELOAD)
        .and_then(|view| view.as_button())
        .and_then(|button| button.as_label_button())
    {
        let action = LoadAction::for_loading(loading.unwrap_or(false));
        let shown = CefString::from(&button.text()).to_string();
        if shown != action.label() {
            button.set_text(Some(&CefString::from(action.label())));
        }
        button.set_enabled(i32::from(loading.is_some()));
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum LoadAction {
    Reload,
    Stop,
}

impl LoadAction {
    fn for_loading(is_loading: bool) -> Self {
        if is_loading {
            return Self::Stop;
        }
        Self::Reload
    }

    fn label(self) -> &'static str {
        match self {
            Self::Reload => "Reload",
            Self::Stop => "Stop",
        }
    }

    fn for_press(is_loading: bool, shown: &str) -> Option<Self> {
        let current = Self::for_loading(is_loading);
        // If CEF changed state since the label was presented, refresh the label
        // instead of interpreting a stale Stop click as an unexpected Reload.
        (shown == current.label()).then_some(current)
    }
}

fn press_load_button(button: &Button, browser: &Browser) -> bool {
    let Some(label) = button.as_label_button() else {
        return false;
    };
    let loading = browser.is_loading() != 0;
    let shown = CefString::from(&label.text()).to_string();
    match LoadAction::for_press(loading, &shown) {
        Some(LoadAction::Reload) => browser.reload(),
        Some(LoadAction::Stop) => browser.stop_load(),
        None => {
            let current = LoadAction::for_loading(loading);
            label.set_text(Some(&CefString::from(current.label())));
            return false;
        }
    }
    true
}

fn set_address(field: &Textfield, url: &str) {
    field.set_text(Some(&CefString::from(url)));
}

fn sync_address(field: &Textfield, browser: &Browser) {
    let address = browser
        .main_frame()
        .map(|frame| CefString::from(&frame.url()).to_string())
        .unwrap_or_default();
    set_address(field, &visible_address(&address));
}

fn supported_url(text: &str) -> Option<Url> {
    let url = Url::parse(text).ok()?;
    (matches!(url.scheme(), "http" | "https")
        && url.host().is_some()
        && url.username().is_empty()
        && url.password().is_none())
    .then_some(url)
}

fn visible_address(text: &str) -> String {
    supported_url(text).map_or_else(String::new, |url| url.to_string())
}

fn input_destination(input: &str) -> Option<Url> {
    let input = input.trim();
    if input.is_empty()
        || input.len() > MAX_ADDRESS_BYTES
        || input.chars().any(char::is_whitespace)
        || input.chars().any(char::is_control)
    {
        return None;
    }
    if input.contains("://") {
        return supported_url(input);
    }
    if input.starts_with(['/', '#', '?', '\\']) {
        return None;
    }
    let url = supported_url(&format!("https://{input}"))?;
    let host = url.host_str()?;
    (host.eq_ignore_ascii_case("localhost") || host.contains('.') || host.starts_with('['))
        .then_some(url)
}

wrap_button_delegate! {
    struct NavigationButton {}

    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: 76, height: 34 }
        }
    }
    impl ButtonDelegate {
        fn on_button_pressed(&self, button: Option<&mut Button>) {
            let Some(button) = button else { return };
            let Some(window) = button.window() else { return };
            let Some(webview) = content_view(&window) else { return };
            let Some(browser) = webview.browser() else { return };
            if browser.is_valid() == 0 {
                return;
            }
            match button.id() {
                BACK if browser.can_go_back() != 0 => browser.go_back(),
                FORWARD if browser.can_go_forward() != 0 => browser.go_forward(),
                RELOAD => {
                    if !press_load_button(button, &browser) {
                        return;
                    }
                }
                HOME => {
                    let Some(frame) = browser.main_frame() else { return };
                    let current = CefString::from(&frame.url()).to_string();
                    if let Some(destination) = launch::home_destination(Some(&current)) {
                        frame.load_url(Some(&CefString::from(destination)));
                    }
                }
                _ => return,
            }
            webview.request_focus();
        }
    }
}

wrap_textfield_delegate! {
    struct AddressEditor {}

    impl ViewDelegate {
        fn on_blur(&self, view: Option<&mut View>) {
            let Some(field) = view.and_then(|view| view.as_textfield()) else { return };
            let Some(window) = field.window() else { return };
            let Some(browser) = content_view(&window).and_then(|view| view.browser()) else { return };
            sync_address(&field, &browser);
        }
    }

    impl TextfieldDelegate {
        fn on_key_event(&self, textfield: Option<&mut Textfield>, event: Option<&KeyEvent>) -> i32 {
            let (Some(field), Some(event)) = (textfield, event) else { return 0 };
            if !matches!(event.type_, KeyEventType::RAWKEYDOWN | KeyEventType::KEYDOWN) {
                return 0;
            }
            let Some(window) = field.window() else { return 0 };
            let Some(webview) = content_view(&window) else { return 0 };
            let Some(browser) = webview.browser() else { return 0 };
            match event.windows_key_code {
                KEY_ENTER => {
                    let text = CefString::from(&field.text()).to_string();
                    let Some(target) = input_destination(&text) else {
                        field.select_all(0);
                        return 1;
                    };
                    if let Some(frame) = browser.main_frame() {
                        frame.load_url(Some(&CefString::from(target.as_str())));
                        webview.request_focus();
                    }
                    1
                }
                KEY_ESCAPE => {
                    sync_address(field, &browser);
                    webview.request_focus();
                    1
                }
                _ => 0,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn load_button_revalidates_the_visible_intent_before_dispatch() {
        assert_eq!(LoadAction::for_loading(false).label(), "Reload");
        assert_eq!(LoadAction::for_loading(true).label(), "Stop");
        let reload = LoadAction::for_press(false, "Reload");
        assert_eq!(reload, Some(LoadAction::Reload));
        assert_eq!(LoadAction::for_press(true, "Stop"), Some(LoadAction::Stop));
        assert_eq!(LoadAction::for_press(false, "Stop"), None);
        assert_eq!(LoadAction::for_press(true, "Reload"), None);
        assert_eq!(LoadAction::for_press(true, ""), None);
    }

    #[test]
    fn explicit_http_and_safe_bare_hosts_are_navigable() {
        for (typed, expected) in [
            (
                "http://127.0.0.1:8000/local?q=fixture",
                "http://127.0.0.1:8000/local?q=fixture",
            ),
            ("  Example.test/path  ", "https://example.test/path"),
            ("localhost:4321", "https://localhost:4321/"),
        ] {
            assert_eq!(input_destination(typed).unwrap().as_str(), expected);
        }
    }

    #[test]
    fn never_turns_text_into_remote_search_or_a_privileged_navigation() {
        for typed in [
            "a search query",
            "javascript:alert(1)",
            "file:///tmp/sample",
            "data:text/html,example",
            launch::start_page(),
            "//example.test",
            "https://name:secret@example.test/",
            "help",
        ] {
            assert!(input_destination(typed).is_none(), "{typed:?}");
        }
    }

    #[test]
    fn address_display_represents_only_supported_current_pages() {
        assert_eq!(
            visible_address("HTTPS://Example.test"),
            "https://example.test/"
        );
        assert!(visible_address("data:text/html,Symul").is_empty());
        assert!(visible_address("https://name:secret@example.test/").is_empty());
    }
}
