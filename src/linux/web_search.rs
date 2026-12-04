//! Trusted, window-local web search chrome. Only the host can open a tab.

use std::{
    cell::RefCell,
    rc::{Rc, Weak},
};

use cef::sys::cef_event_flags_t as EventFlags;
use cef::*;
use symul::search::{SearchProvider, SearchSubmission, WebSearchDraft};
use symul_chrome::TabId;

use super::{appearance::ChromeAppearance, tabs::Tabs};

pub(super) const CLOSE_SEARCH: i32 = 154;
const PANEL_ID: i32 = 190;
const DUCK_ID: i32 = 191;
const BRAVE_ID: i32 = 192;
const QUERY_ID: i32 = 193;
const SUBMIT_ID: i32 = 194;
const STATUS_ID: i32 = 195;
const KEY_ESCAPE: i32 = 27;
const KEY_RETURN: i32 = 13;
const ROW_HEIGHT: i32 = 28;
// Native retention bound; the portable draft independently validates bytes.
const MAX_EDIT_BYTES: usize = 512;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct SearchOwner {
    pub(super) tab: TabId,
    pub(super) browser: i32,
    pub(super) generation: u64,
}

#[derive(Clone, Copy)]
pub(super) enum SearchOutcome {
    Opened,
    NoRoom,
    Stale,
    Unavailable,
}

#[derive(Clone, Copy)]
struct Active {
    owner: SearchOwner,
    serial: u64,
    can_open: bool,
    pending: bool,
}

#[derive(Default)]
struct State {
    serial: u64,
    active: Option<Active>,
    provider: Option<SearchProvider>,
    draft: WebSearchDraft,
    rejected_edit: bool,
    unavailable: bool,
}

impl State {
    fn begin(&mut self, owner: SearchOwner, can_open: bool) -> bool {
        let Some(serial) = self.serial.checked_add(1) else {
            return false;
        };
        self.serial = serial;
        self.draft.clear_query();
        self.rejected_edit = false;
        self.unavailable = false;
        self.active = Some(Active {
            owner,
            serial,
            can_open,
            pending: false,
        });
        true
    }

    fn cancel(&mut self) -> Option<SearchOwner> {
        self.draft.clear_query();
        self.rejected_edit = false;
        self.unavailable = false;
        self.active.take().map(|active| active.owner)
    }

    fn edit(&mut self, text: &str) {
        self.rejected_edit = text.len() > MAX_EDIT_BYTES || text.chars().any(char::is_control);
        self.unavailable = false;
        self.draft.set_query(text);
    }

    fn prepare(&mut self) -> Option<(Active, SearchSubmission)> {
        let active = self.active.as_mut()?;
        if !active.can_open || active.pending || self.rejected_edit || self.unavailable {
            return None;
        }
        let submission = self.draft.submit().ok()?;
        active.pending = true;
        Some((*active, submission))
    }

    fn button_enabled(&self) -> bool {
        self.active
            .is_some_and(|active| active.can_open && !active.pending)
            && !self.rejected_edit
            && !self.unavailable
            && self.draft.can_submit()
    }

    fn status(&self) -> &'static str {
        if self.rejected_edit {
            "Use up to 512 UTF-8 bytes without control characters."
        } else if self.unavailable {
            "Could not open a tab. Edit the query to retry."
        } else if self.active.is_some_and(|active| !active.can_open) {
            "Tab limit reached."
        } else {
            match self.provider {
                None => "Choose a provider. Nothing has been sent.",
                Some(SearchProvider::DuckDuckGo) => "Search sends your query to DuckDuckGo.",
                Some(SearchProvider::Brave) => "Search sends your query to Brave Search.",
            }
        }
    }
}

struct Driver {
    tabs: Weak<Tabs>,
    state: RefCell<State>,
    appearance: ChromeAppearance,
}

#[derive(Clone)]
pub(super) struct WebSearch {
    panel: Panel,
    driver: Rc<Driver>,
}

impl WebSearch {
    pub(super) fn build(tabs: Weak<Tabs>, appearance: ChromeAppearance) -> Option<Self> {
        let driver = Rc::new(Driver {
            tabs,
            state: RefCell::new(State::default()),
            appearance,
        });
        let panel = panel_create(None)?;
        panel.set_id(PANEL_ID);
        panel.set_to_box_layout(Some(&BoxLayoutSettings {
            horizontal: 0,
            between_child_spacing: 3,
            inside_border_insets: Insets {
                top: 3,
                bottom: 3,
                left: 8,
                right: 8,
            },
            cross_axis_alignment: AxisAlignment::STRETCH,
            ..BoxLayoutSettings::default()
        }))?;
        let (providers, _) = row()?;
        let duck = control(
            &driver,
            Action::Provider(SearchProvider::DuckDuckGo),
            DUCK_ID,
            "DuckDuckGo",
            110,
        )?;
        let brave = control(
            &driver,
            Action::Provider(SearchProvider::Brave),
            BRAVE_ID,
            "Brave Search",
            110,
        )?;
        providers.add_child_view(Some(&mut View::from(&duck)));
        providers.add_child_view(Some(&mut View::from(&brave)));
        panel.add_child_view(Some(&mut View::from(&providers)));

        let (editor, flex) = row()?;
        let mut editor_delegate = QueryEditor::new(Rc::clone(&driver));
        let query = textfield_create(Some(&mut editor_delegate))?;
        query.set_id(QUERY_ID);
        query.set_placeholder_text(Some(&CefString::from("Search the web")));
        query.set_accessible_name(Some(&CefString::from("Web search terms")));
        let mut query_view = View::from(&query);
        editor.add_child_view(Some(&mut query_view));
        flex.set_flex_for_view(Some(&mut query_view), 1);
        let search = control(&driver, Action::Submit, SUBMIT_ID, "Search", 80)?;
        search.set_enabled(0);
        editor.add_child_view(Some(&mut View::from(&search)));
        panel.add_child_view(Some(&mut View::from(&editor)));

        let info = control(&driver, Action::Noop, STATUS_ID, "", 1)?;
        info.set_enabled(0);
        info.set_focusable(0);
        panel.add_child_view(Some(&mut View::from(&info)));

        for surface in [&panel, &providers, &editor] {
            appearance.apply_tab_strip(surface);
        }
        panel.set_visible(0);
        Some(Self { panel, driver })
    }

    pub(super) fn attach(&self, window: &Window) {
        window.add_child_view(Some(&mut View::from(&self.panel)));
    }

    pub(super) fn is_open(&self) -> bool {
        self.panel.is_visible() != 0
    }

    pub(super) fn open(&self, window: &Window, owner: SearchOwner, can_open: bool) -> bool {
        if self.is_open() || !self.driver.state.borrow_mut().begin(owner, can_open) {
            return false;
        }
        if let Some(field) = field(window) {
            field.set_text(Some(&CefString::from("")));
        }
        self.panel.set_visible(1);
        window.set_accelerator(CLOSE_SEARCH, KEY_ESCAPE, 0, 0, 0, 1);
        render(window, &self.driver);
        window.layout();
        if self.driver.state.borrow().provider.is_some() {
            if let Some(field) = field(window) {
                field.request_focus();
            }
        } else if let Some(button) = button(window, DUCK_ID) {
            // Focus is not selection; submission remains disabled.
            button.request_focus();
        }
        true
    }

    pub(super) fn dismiss(&self, window: &Window, restore_source: bool) -> bool {
        close(window, &self.driver, restore_source)
    }
}

fn row() -> Option<(Panel, BoxLayout)> {
    let panel = panel_create(None)?;
    let flex = panel.set_to_box_layout(Some(&BoxLayoutSettings {
        horizontal: 1,
        between_child_spacing: 6,
        cross_axis_alignment: AxisAlignment::STRETCH,
        ..BoxLayoutSettings::default()
    }))?;
    Some((panel, flex))
}

fn field(window: &Window) -> Option<Textfield> {
    window.view_for_id(QUERY_ID)?.as_textfield()
}

fn button(window: &Window, id: i32) -> Option<LabelButton> {
    window.view_for_id(id)?.as_button()?.as_label_button()
}

fn visible(window: &Window) -> Option<View> {
    window
        .view_for_id(PANEL_ID)
        .filter(|panel| panel.is_visible() != 0)
}

fn close(window: &Window, driver: &Driver, restore_source: bool) -> bool {
    let owner = driver.state.borrow_mut().cancel();
    let Some(panel) = visible(window) else {
        return false;
    };
    window.remove_accelerator(CLOSE_SEARCH);
    panel.set_visible(0);
    if let Some(field) = field(window) {
        field.set_text(Some(&CefString::from("")));
    }
    window.layout();
    if restore_source && let (Some(tabs), Some(owner)) = (driver.tabs.upgrade(), owner) {
        tabs.restore_web_search_focus(window, owner);
    }
    true
}

fn render(window: &Window, driver: &Driver) {
    let (provider, enabled, status) = {
        let state = driver.state.borrow();
        (state.provider, state.button_enabled(), state.status())
    };
    for (id, choice, label, selected_label) in [
        (
            DUCK_ID,
            SearchProvider::DuckDuckGo,
            "DuckDuckGo",
            "DuckDuckGo, selected search provider",
        ),
        (
            BRAVE_ID,
            SearchProvider::Brave,
            "Brave Search",
            "Brave Search, selected search provider",
        ),
    ] {
        if let Some(button) = button(window, id) {
            let selected = provider == Some(choice);
            driver.appearance.apply_tab(&button, selected);
            button.set_accessible_name(Some(&CefString::from(if selected {
                selected_label
            } else {
                label
            })));
        }
    }
    if let Some(button) = button(window, SUBMIT_ID) {
        driver.appearance.apply_tab(&button, false);
        button.set_enabled(i32::from(enabled));
    }
    if let Some(button) = button(window, STATUS_ID) {
        button.set_text(Some(&CefString::from(status)));
        button.set_accessible_name(Some(&CefString::from(status)));
    }
}

fn submit(window: &Window, driver: &Driver) {
    if visible(window).is_none() || window.is_active() == 0 {
        return;
    }
    let Some(tabs) = driver.tabs.upgrade() else {
        close(window, driver, false);
        return;
    };
    let prepared = {
        let mut state = driver.state.borrow_mut();
        if state.active.is_none_or(|active| active.pending)
            || state.rejected_edit
            || state.unavailable
        {
            return;
        }
        let Some(field) = field(window) else { return };
        let text = CefString::from(&field.text()).to_string();
        state.edit(&text);
        state.prepare()
    };
    let Some((attempt, submission)) = prepared else {
        render(window, driver);
        return;
    };
    // The host revalidates the native window, page identity, document
    // generation and available slot. Do not call out while holding state.
    let outcome = tabs.submit_web_search(window, attempt.owner, submission);
    {
        let mut state = driver.state.borrow_mut();
        let Some(active) = state
            .active
            .as_mut()
            .filter(|active| active.serial == attempt.serial)
        else {
            return;
        };
        active.pending = false;
        if matches!(outcome, SearchOutcome::NoRoom) {
            active.can_open = false;
        }
        state.unavailable = matches!(outcome, SearchOutcome::Unavailable);
    }
    if matches!(outcome, SearchOutcome::Opened | SearchOutcome::Stale) {
        close(window, driver, false);
    } else {
        render(window, driver);
    }
}

#[derive(Clone, Copy)]
enum Action {
    Provider(SearchProvider),
    Submit,
    Noop,
}

fn control(
    driver: &Rc<Driver>,
    action: Action,
    id: i32,
    label: &str,
    width: i32,
) -> Option<LabelButton> {
    let mut delegate = SearchButton::new(Rc::clone(driver), action, width);
    let button = label_button_create(Some(&mut delegate), Some(&CefString::from(label)))?;
    button.set_id(id);
    button.set_accessible_name(Some(&CefString::from(label)));
    button.set_focusable(i32::from(!matches!(action, Action::Noop)));
    Some(button)
}

wrap_button_delegate! {
    struct SearchButton {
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
            let Some(window) = button
                .filter(|button| button.is_enabled() != 0)
                .and_then(|button| button.window())
            else { return };
            if visible(&window).is_none() || window.is_active() == 0 {
                return;
            }
            match self.action {
                Action::Provider(provider) => {
                    {
                        let mut state = self.driver.state.borrow_mut();
                        if state.active.is_none_or(|active| active.pending) {
                            return;
                        }
                        state.provider = Some(provider);
                        state.draft.choose_provider(provider);
                        state.unavailable = false;
                    }
                    // Do not hand a held Enter from a provider button into
                    // the query editor as a subsequent Search action.
                    render(&window, &self.driver);
                }
                Action::Submit => submit(&window, &self.driver),
                Action::Noop => {}
            }
        }
    }
}

wrap_textfield_delegate! {
    struct QueryEditor {
        driver: Rc<Driver>,
    }

    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: 132, height: ROW_HEIGHT }
        }
    }

    impl TextfieldDelegate {
        fn on_after_user_action(&self, field: Option<&mut Textfield>) {
            let Some(field) = field else { return };
            let Some(window) = field.window() else { return };
            if visible(&window).is_none() {
                return;
            }
            let text = CefString::from(&field.text()).to_string();
            self.driver.state.borrow_mut().edit(&text);
            if text.len() > MAX_EDIT_BYTES {
                field.set_text(Some(&CefString::from("")));
            }
            render(&window, &self.driver);
        }

        fn on_key_event(&self, field: Option<&mut Textfield>, event: Option<&KeyEvent>) -> i32 {
            let (Some(field), Some(event)) = (field, event) else { return 0 };
            const MODIFIERS: u32 = EventFlags::CEF_EVENTFLAG_SHIFT_DOWN.0
                | EventFlags::CEF_EVENTFLAG_CONTROL_DOWN.0
                | EventFlags::CEF_EVENTFLAG_ALT_DOWN.0
                | EventFlags::CEF_EVENTFLAG_COMMAND_DOWN.0
                | EventFlags::CEF_EVENTFLAG_ALTGR_DOWN.0;
            if field.has_focus() == 0
                || event.type_ != KeyEventType::RAWKEYDOWN
                || event.windows_key_code != KEY_RETURN
                || event.modifiers & MODIFIERS != 0
            {
                return 0;
            }
            if event.modifiers & EventFlags::CEF_EVENTFLAG_IS_REPEAT.0 == 0
                && let Some(window) = field.window()
            {
                submit(&window, &self.driver);
            }
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use symul_chrome::Chrome;

    fn owner() -> SearchOwner {
        let mut model = Chrome::default();
        SearchOwner {
            tab: model.open_tab("fixture").unwrap(),
            browser: 42,
            generation: 7,
        }
    }

    #[test]
    fn no_choice_or_valid_query_means_no_submission_and_pending_is_one_shot() {
        let mut state = State::default();
        assert!(state.begin(owner(), true));
        state.edit("local draft");
        assert!(state.prepare().is_none());
        state.provider = Some(SearchProvider::DuckDuckGo);
        state.draft.choose_provider(SearchProvider::DuckDuckGo);
        assert!(state.prepare().is_some());
        assert!(state.prepare().is_none());
        assert_eq!(state.cancel(), Some(owner()));
        assert!(state.prepare().is_none());
        assert!(state.begin(owner(), true));
        // The provider is still chosen, but no canceled text remains.
        assert!(state.prepare().is_none());
    }

    #[test]
    fn capacity_and_failed_allocation_block_repeated_submission() {
        let mut state = State {
            provider: Some(SearchProvider::Brave),
            ..State::default()
        };
        state.draft.choose_provider(SearchProvider::Brave);
        assert!(state.begin(owner(), false));
        state.edit("local draft");
        assert!(state.prepare().is_none());
        assert!(state.begin(owner(), true));
        state.edit("local draft");
        state.unavailable = true;
        assert!(state.prepare().is_none());
        state.edit("changed local draft");
        assert!(state.prepare().is_some());
    }
}
