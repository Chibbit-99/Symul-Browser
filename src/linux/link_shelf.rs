//! An in-window shelf of addresses the user explicitly added for this session.
//! The native host, not the shelf, may open a selected address in a new tab.

use std::{cell::RefCell, rc::Rc};

use cef::*;
use url::{Position, Url};

use super::appearance::ChromeAppearance;

mod eligible_site;

pub(super) const CLOSE_SHELF: i32 = 152;
const PANEL: i32 = 180;
const INPUT: i32 = 181;
const STATUS: i32 = 182;
const ENTRY: i32 = 183;
const PREVIOUS: i32 = 184;
const NEXT: i32 = 185;
const OPEN: i32 = 186;
const REMOVE: i32 = 187;
const ADD_SITE: i32 = 188;
const ROW_HEIGHT: i32 = 26;
const LIMIT: usize = 6;
const URL_BYTES: usize = eligible_site::MAX_URL_BYTES;
const DISPLAY_CHARS: usize = 25;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum Status {
    #[default]
    Ready,
    Added,
    AlreadyAdded,
    Invalid,
    TooLong,
    AtCapacity,
    Removed,
    NoRoom,
    SiteUnavailable,
}

impl Status {
    fn label(self) -> &'static str {
        match self {
            Self::Ready => "Cleared when this window closes",
            Self::Added => "Link added",
            Self::AlreadyAdded => "Link already added",
            Self::Invalid => "Enter a full HTTP or HTTPS URL",
            Self::TooLong => "That address is too long",
            Self::AtCapacity => "Six links max. Remove one first.",
            Self::Removed => "Link removed",
            Self::NoRoom => "No room for a new tab",
            Self::SiteUnavailable => "Open a loaded site root first",
        }
    }
}

#[derive(Default)]
struct SessionLinks {
    records: Vec<Url>,
    selected: usize,
    status: Status,
}

impl SessionLinks {
    fn add(&mut self, raw: &str) -> Status {
        self.add_checked(checked_url(raw))
    }

    fn add_site(&mut self, observed: Option<&str>) -> Status {
        let address = observed
            .and_then(eligible_site::parse)
            .ok_or(Status::SiteUnavailable);
        self.add_checked(address)
    }

    fn add_checked(&mut self, checked: Result<Url, Status>) -> Status {
        self.status = match checked {
            Err(status) => status,
            Ok(address) => {
                if let Some(existing) = self.records.iter().position(|url| *url == address) {
                    self.selected = existing;
                    Status::AlreadyAdded
                } else if self.records.len() >= LIMIT {
                    Status::AtCapacity
                } else {
                    self.records.push(address);
                    self.selected = self.records.len() - 1;
                    Status::Added
                }
            }
        };
        self.status
    }

    fn current(&self) -> Option<&Url> {
        self.records.get(self.selected)
    }

    fn step(&mut self, forward: bool) {
        if forward {
            self.selected = (self.selected + 1).min(self.records.len().saturating_sub(1));
        } else {
            self.selected = self.selected.saturating_sub(1);
        }
    }

    fn remove(&mut self) {
        if self.current().is_some() {
            self.records.remove(self.selected);
            self.selected = self.selected.min(self.records.len().saturating_sub(1));
            self.status = Status::Removed;
        }
    }
}

fn checked_url(raw: &str) -> Result<Url, Status> {
    if raw.len() > URL_BYTES {
        return Err(Status::TooLong);
    }
    if raw.contains('\\') || raw.chars().any(|ch| ch.is_control() || ch.is_whitespace()) {
        return Err(Status::Invalid);
    }
    let (scheme, rest) = raw.split_once("://").ok_or(Status::Invalid)?;
    if !scheme.eq_ignore_ascii_case("https") && !scheme.eq_ignore_ascii_case("http") {
        return Err(Status::Invalid);
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if authority.is_empty() || authority.contains('@') {
        return Err(Status::Invalid);
    }
    let url = Url::parse(raw).map_err(|_| Status::Invalid)?;
    if url.host_str().is_none() || !url.username().is_empty() || url.password().is_some() {
        return Err(Status::Invalid);
    }
    if url.as_str().len() > URL_BYTES {
        return Err(Status::TooLong);
    }
    Ok(url)
}

fn display_address(address: &Url) -> String {
    // Slice only through the end of the path, never through a query or fragment.
    let safe = &address[Position::BeforeScheme..Position::AfterPath];
    let mut chars = safe.chars();
    let mut label: String = chars.by_ref().take(DISPLAY_CHARS).collect();
    if chars.next().is_some() {
        label.push('…');
    }
    label
}

type OpenLink = dyn Fn(&Window, &str) -> bool;
type CaptureSite = dyn Fn(&Window) -> Option<String>;
type RestoreFocus = dyn Fn(&Window);

struct Driver {
    links: RefCell<SessionLinks>,
    open_link: Box<OpenLink>,
    capture_site: Box<CaptureSite>,
    restore_menu_focus: Box<RestoreFocus>,
}

#[derive(Clone, Copy)]
enum Action {
    Add,
    AddSite,
    Previous,
    Next,
    Open,
    Remove,
    Close,
    Display,
}

#[derive(Clone)]
pub(super) struct LinkShelf {
    panel: Panel,
    driver: Rc<Driver>,
}

impl LinkShelf {
    /// The callbacks should capture only a weak handle to the native owner.
    /// A false open result keeps the shelf open and displays a fixed message.
    /// The capture callback must only read the verified current native document.
    pub(super) fn build(
        appearance: ChromeAppearance,
        open_link: impl Fn(&Window, &str) -> bool + 'static,
        capture_site: impl Fn(&Window) -> Option<String> + 'static,
        restore_menu_focus: impl Fn(&Window) + 'static,
    ) -> Option<Self> {
        let driver = Rc::new(Driver {
            links: RefCell::new(SessionLinks::default()),
            open_link: Box::new(open_link),
            capture_site: Box::new(capture_site),
            restore_menu_focus: Box::new(restore_menu_focus),
        });
        let panel = panel_create(None)?;
        panel.set_id(PANEL);
        panel.set_to_box_layout(Some(&BoxLayoutSettings {
            horizontal: 0,
            between_child_spacing: 2,
            inside_border_insets: Insets {
                top: 4,
                bottom: 4,
                left: 8,
                right: 8,
            },
            cross_axis_alignment: AxisAlignment::STRETCH,
            ..BoxLayoutSettings::default()
        }))?;
        appearance.apply_tab_strip(&panel);
        let (header, header_layout) = row()?;
        let heading = control(
            &driver,
            appearance,
            Action::Display,
            0,
            "Session links",
            120,
        )?;
        add_flexible(&header, &header_layout, View::from(&heading));
        let close = control(&driver, appearance, Action::Close, 0, "Close", 62)?;
        header.add_child_view(Some(&mut View::from(&close)));
        panel.add_child_view(Some(&mut View::from(&header)));

        let (form, form_layout) = row()?;
        let mut editor = LinkEditor::new(Rc::clone(&driver));
        let input = textfield_create(Some(&mut editor))?;
        input.set_id(INPUT);
        input.set_accessible_name(Some(&CefString::from("Session link URL")));
        input.set_placeholder_text(Some(&CefString::from("https://example.com")));
        add_flexible(&form, &form_layout, View::from(&input));
        let add = control(&driver, appearance, Action::Add, 0, "Add", 62)?;
        form.add_child_view(Some(&mut View::from(&add)));
        panel.add_child_view(Some(&mut View::from(&form)));

        let status = control(&driver, appearance, Action::Display, STATUS, "", 180)?;
        panel.add_child_view(Some(&mut View::from(&status)));

        let (list, list_layout) = row()?;
        let previous = control(&driver, appearance, Action::Previous, PREVIOUS, "Prev", 50)?;
        previous.set_accessible_name(Some(&CefString::from("Previous session link")));
        let entry = control(&driver, appearance, Action::Display, ENTRY, "", 128)?;
        let next = control(&driver, appearance, Action::Next, NEXT, "Next", 50)?;
        next.set_accessible_name(Some(&CefString::from("Next session link")));
        list.add_child_view(Some(&mut View::from(&previous)));
        add_flexible(&list, &list_layout, View::from(&entry));
        list.add_child_view(Some(&mut View::from(&next)));
        panel.add_child_view(Some(&mut View::from(&list)));

        let (actions, _) = row()?;
        let open = control(
            &driver,
            appearance,
            Action::Open,
            OPEN,
            "Open in new tab",
            144,
        )?;
        let remove = control(&driver, appearance, Action::Remove, REMOVE, "Remove", 82)?;
        // 144 + 82 + 66 + two 6px gaps + two 8px panel insets = 320px.
        let add_site = control(
            &driver,
            appearance,
            Action::AddSite,
            ADD_SITE,
            "Add site",
            66,
        )?;
        let name = CefString::from("Add the current site root to Session Links");
        add_site.set_accessible_name(Some(&name));
        add_site.set_tooltip_text(Some(&name));
        actions.add_child_view(Some(&mut View::from(&open)));
        actions.add_child_view(Some(&mut View::from(&remove)));
        actions.add_child_view(Some(&mut View::from(&add_site)));
        panel.add_child_view(Some(&mut View::from(&actions)));
        panel.set_visible(0);

        Some(Self { panel, driver })
    }

    pub(super) fn attach(&self, window: &Window) {
        window.add_child_view(Some(&mut View::from(&self.panel)));
    }

    pub(super) fn is_open(&self) -> bool {
        self.panel.is_visible() != 0
    }

    pub(super) fn open(&self, window: &Window) {
        if self.is_open() {
            return;
        }
        self.driver.links.borrow_mut().status = Status::Ready;
        self.panel.set_visible(1);
        window.set_accelerator(CLOSE_SHELF, 27, 0, 0, 0, 1);
        render(window, &self.driver);
        window.layout();
        if let Some(input) = field(window) {
            input.request_focus();
        }
    }

    pub(super) fn close(&self, window: &Window, restore_focus: bool) -> bool {
        hide(window, &self.driver, restore_focus)
    }
}

fn row() -> Option<(Panel, BoxLayout)> {
    let panel = panel_create(None)?;
    let layout = panel.set_to_box_layout(Some(&BoxLayoutSettings {
        horizontal: 1,
        between_child_spacing: 6,
        cross_axis_alignment: AxisAlignment::STRETCH,
        ..BoxLayoutSettings::default()
    }))?;
    Some((panel, layout))
}

fn add_flexible(panel: &Panel, layout: &BoxLayout, mut view: View) {
    panel.add_child_view(Some(&mut view));
    layout.set_flex_for_view(Some(&mut view), 1);
}

fn field(window: &Window) -> Option<Textfield> {
    window.view_for_id(INPUT)?.as_textfield()
}

fn button(window: &Window, id: i32) -> Option<LabelButton> {
    window.view_for_id(id)?.as_button()?.as_label_button()
}

fn set_label(window: &Window, id: i32, label: &str) {
    if let Some(button) = button(window, id) {
        let text = CefString::from(label);
        button.set_text(Some(&text));
        button.set_accessible_name(Some(&text));
    }
}

fn visible_panel(window: &Window) -> Option<View> {
    window
        .view_for_id(PANEL)
        .filter(|panel| panel.is_visible() != 0)
}

fn hide(window: &Window, driver: &Driver, restore_focus: bool) -> bool {
    window.remove_accelerator(CLOSE_SHELF);
    let Some(panel) = visible_panel(window) else {
        return false;
    };
    if let Some(input) = field(window) {
        input.set_text(Some(&CefString::from("")));
    }
    panel.set_visible(0);
    window.layout();
    if restore_focus {
        (driver.restore_menu_focus)(window);
    }
    true
}

fn render(window: &Window, driver: &Driver) {
    let (label, status, previous, next, can_act) = {
        let links = driver.links.borrow();
        let current = links.current();
        let label = current.map_or_else(
            || "No session links".to_owned(),
            |address| {
                format!(
                    "{}/{}  {}",
                    links.selected + 1,
                    links.records.len(),
                    display_address(address)
                )
            },
        );
        (
            label,
            links.status,
            current.is_some() && links.selected > 0,
            current.is_some() && links.selected + 1 < links.records.len(),
            current.is_some(),
        )
    };
    set_label(window, ENTRY, &label);
    set_label(window, STATUS, status.label());
    for (id, enabled) in [
        (PREVIOUS, previous),
        (NEXT, next),
        (OPEN, can_act),
        (REMOVE, can_act),
    ] {
        if let Some(control) = button(window, id) {
            control.set_enabled(i32::from(enabled));
        }
    }
}

fn dispatch(window: &Window, driver: &Driver, action: Action) {
    if visible_panel(window).is_none() {
        return;
    }
    match action {
        Action::Add => {
            let Some(input) = field(window) else { return };
            let text = CefString::from(&input.text()).to_string();
            let status = driver.links.borrow_mut().add(&text);
            if matches!(status, Status::Added | Status::AlreadyAdded) {
                input.set_text(Some(&CefString::from("")));
            }
        }
        Action::AddSite => {
            // Resolve once at the gesture, never while painting or from the text field.
            let current = (driver.capture_site)(window);
            driver.links.borrow_mut().add_site(current.as_deref());
        }
        Action::Previous | Action::Next => {
            driver
                .links
                .borrow_mut()
                .step(matches!(action, Action::Next));
        }
        Action::Open => {
            let destination = driver
                .links
                .borrow()
                .current()
                .map(|url| url.as_str().to_owned());
            let Some(destination) = destination else {
                return;
            };
            if (driver.open_link)(window, &destination) {
                hide(window, driver, false);
                return;
            }
            driver.links.borrow_mut().status = Status::NoRoom;
        }
        Action::Remove => {
            driver.links.borrow_mut().remove();
            if driver.links.borrow().current().is_none()
                && let Some(input) = field(window)
            {
                input.request_focus();
            }
        }
        Action::Close => {
            hide(window, driver, true);
            return;
        }
        Action::Display => return,
    }
    render(window, driver);
    let pager_ids = match action {
        Action::Previous => Some((PREVIOUS, NEXT)),
        Action::Next => Some((NEXT, PREVIOUS)),
        _ => None,
    };
    if let Some((pressed, opposite)) = pager_ids
        && button(window, pressed).is_some_and(|button| button.is_enabled() == 0)
        && let Some(opposite) = button(window, opposite).filter(|button| button.is_enabled() != 0)
    {
        opposite.request_focus();
    }
}

fn control(
    driver: &Rc<Driver>,
    appearance: ChromeAppearance,
    action: Action,
    id: i32,
    text: &str,
    width: i32,
) -> Option<LabelButton> {
    let mut delegate = ShelfButton::new(Rc::clone(driver), action, width);
    let text = CefString::from(text);
    let button = label_button_create(Some(&mut delegate), Some(&text))?;
    if id != 0 {
        button.set_id(id);
    }
    button.set_accessible_name(Some(&text));
    let interactive = !matches!(action, Action::Display);
    button.set_focusable(i32::from(interactive));
    button.set_enabled(i32::from(interactive));
    appearance.apply_tab(&button, false);
    Some(button)
}

wrap_button_delegate! {
    struct ShelfButton {
        driver: Rc<Driver>,
        action: Action,
        width: i32,
    }

    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: self.width, height: ROW_HEIGHT }
        }
    }

    impl ButtonDelegate {
        fn on_button_pressed(&self, button: Option<&mut Button>) {
            if let Some(button) = button
                && button.is_enabled() != 0
                && let Some(window) = button.window()
            {
                dispatch(&window, &self.driver, self.action);
            }
        }
    }
}

wrap_textfield_delegate! {
    struct LinkEditor {
        driver: Rc<Driver>,
    }

    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: 168, height: ROW_HEIGHT }
        }
    }

    impl TextfieldDelegate {
        fn on_after_user_action(&self, input: Option<&mut Textfield>) {
            if let Some(input) = input
                && let Some(window) = input.window()
                && visible_panel(&window).is_some()
                && CefString::from(&input.text()).to_string().len() > URL_BYTES
            {
                // Never truncate to a different, possibly valid destination.
                input.set_text(Some(&CefString::from("")));
                self.driver.links.borrow_mut().status = Status::TooLong;
                render(&window, &self.driver);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adds_only_full_web_addresses_and_removes_only_the_selected_entry() {
        let mut shelf = SessionLinks::default();
        assert_eq!(shelf.add("https://example.test/a"), Status::Added);
        assert_eq!(shelf.add("https://example.test/b"), Status::Added);
        shelf.step(false);
        assert_eq!(shelf.current().unwrap().as_str(), "https://example.test/a");
        shelf.remove();
        assert_eq!(shelf.current().unwrap().as_str(), "https://example.test/b");
        assert_eq!(shelf.records.len(), 1);
        assert_eq!(shelf.add("example.test/c"), Status::Invalid);
    }

    #[test]
    fn numbering_stays_bounded_and_duplicate_selection_does_not_insert() {
        let mut shelf = SessionLinks::default();
        for i in 0..LIMIT {
            assert_eq!(
                shelf.add(&format!("http://example.test/{i}")),
                Status::Added
            );
        }
        assert_eq!(shelf.add("http://example.test/new"), Status::AtCapacity);
        assert_eq!(shelf.add("HTTP://Example.test:80/0"), Status::AlreadyAdded);
        assert_eq!(shelf.selected, 0);
        shelf.step(false);
        assert_eq!(shelf.selected, 0);
        assert_eq!(shelf.records.len(), LIMIT);
        assert!(SessionLinks::default().current().is_none());
    }

    #[test]
    fn adding_the_current_site_is_separate_and_reuses_duplicate_and_capacity_rules() {
        let mut shelf = SessionLinks::default();
        assert_eq!(shelf.add_site(None), Status::SiteUnavailable);
        assert_eq!(
            shelf.add_site(Some("https://example.test/private")),
            Status::SiteUnavailable
        );
        assert_eq!(shelf.add_site(Some("https://example.test/")), Status::Added);
        assert_eq!(
            shelf.add_site(Some("https://example.test/")),
            Status::AlreadyAdded
        );
        assert_eq!(shelf.records.len(), 1);

        // Only the explicit typed-address flow may still add full URLs.
        assert_eq!(
            shelf.add("https://example.test/private?manual=1"),
            Status::Added
        );
        for i in 2..LIMIT {
            assert_eq!(shelf.add(&format!("https://other.test/{i}")), Status::Added);
        }
        assert_eq!(
            shelf.add_site(Some("https://third.test/")),
            Status::AtCapacity
        );
        assert_eq!(
            shelf.add_site(Some("https://example.test/")),
            Status::AlreadyAdded
        );
        assert_eq!(shelf.current().unwrap().as_str(), "https://example.test/");
        assert_eq!(shelf.records.len(), LIMIT);
    }

    #[test]
    fn accepts_no_credentials_wrong_schemes_controls_or_rewritten_prefixes() {
        for raw in [
            "https://u:p@example.test/a",
            "https://@example.test/a",
            "https:///example.test/a",
            "https://example.test/a\tb",
            "https://example.test/a\\b",
            "https://example.test/a b",
            "file:///tmp/example",
            "data:text/plain,example",
        ] {
            assert_eq!(checked_url(raw), Err(Status::Invalid));
        }
        let raw = format!("https://example.test/{}", "x".repeat(URL_BYTES));
        assert_eq!(checked_url(&raw), Err(Status::TooLong));
        let expanded = format!("https://example.test/{}", "é".repeat(400));
        assert!(expanded.len() < URL_BYTES);
        assert_eq!(checked_url(&expanded), Err(Status::TooLong));
    }

    #[test]
    fn only_the_exact_open_address_keeps_query_and_fragment() {
        let input = "https://a.test/a?token=hidden#also-hidden";
        let address = checked_url(input).unwrap();
        assert_eq!(address.as_str(), input);
        assert_eq!(display_address(&address), "https://a.test/a");
        let long = checked_url("https://example.test/a/a/a/a/a/a/a/a/a/a").unwrap();
        assert!(display_address(&long).ends_with('…'));
        assert!(display_address(&long).chars().count() <= DISPLAY_CHARS + 1);
    }
}
