//! Native in-window tab search. This module never creates or destroys a browser.

use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
};

use cef::sys::cef_event_flags_t as EventFlags;
use cef::*;
use symul_chrome::{Chrome, SwitcherKey, Tab, TabId};

use super::{
    appearance::ChromeAppearance,
    closed_pages::ReopenEntry,
    concept_titlebar, tab_audio,
    tabs::{PinPickerTarget, Tabs, ToolbarReceipt},
};

mod row_shape;
use row_shape::RowShape;

#[path = "work_tab_picker.rs"]
mod work_tab_picker;
pub(super) use work_tab_picker::{
    Context as WorkContext, MIN_WIDTH as WORK_MIN_WIDTH, Outcome as WorkOutcome, WorkPicker,
};

pub(super) const TOGGLE: i32 = 115;
pub(super) const ESCAPE_PICKER: i32 = 117;
pub(super) const SUMMARY_WIDTH: i32 = 204;
const KEY_A: i32 = 65;
const KEY_ENTER: i32 = 13;
const KEY_ESCAPE: i32 = 27;
const KEY_PAGE_UP: i32 = 33;
const KEY_PAGE_DOWN: i32 = 34;
// Conservative viewport budget, not a row geometry estimate: observed stock
// chrome up to 88px + 44px picker header/insets + 6 * 32px row slots,
// with one 28px row of clearance. Still require actual drawn bounds below.
const LIVE_ENDPOINT_MIN_CLIENT_HEIGHT: i32 = 352;
const KEY_UP: i32 = 38;
const KEY_DOWN: i32 = 40;
const MAX_QUERY_CHARS: usize = 128;
const NEW_TAB_WIDTH: i32 = 44;
const PIN_WIDTH: i32 = 136;
const RECENT_CLEAR_MIN_WIDTH: i32 = 456;
const RECENT_CLEAR_WIDTH: i32 = 108;
const RESULT_TITLE_CHARS: usize = 52;
const MUTED_RESULT_PREFIX: &str = "Muted · ";
const PINNED_RESULT_PREFIX: &str = "Pinned · ";
const PINNED_MUTED_RESULT_PREFIX: &str = "Pinned, muted · ";
const ROW_HOST_SEPARATOR: &str = " · ";
const SHORT_HOST_BYTES: usize = 14;

fn live_search_endpoint_key(event: &KeyEvent) -> Option<SwitcherKey> {
    const EXCLUDED: u32 = EventFlags::CEF_EVENTFLAG_ALT_DOWN.0
        | EventFlags::CEF_EVENTFLAG_ALTGR_DOWN.0
        | EventFlags::CEF_EVENTFLAG_SHIFT_DOWN.0
        | EventFlags::CEF_EVENTFLAG_CONTROL_DOWN.0
        | EventFlags::CEF_EVENTFLAG_COMMAND_DOWN.0
        | EventFlags::CEF_EVENTFLAG_IS_KEY_PAD.0
        | EventFlags::CEF_EVENTFLAG_IS_REPEAT.0;
    if event.type_ != KeyEventType::RAWKEYDOWN
        || event.is_system_key != 0
        || event.modifiers & EXCLUDED != 0
    {
        return None;
    }
    match event.windows_key_code {
        KEY_PAGE_UP => Some(SwitcherKey::First),
        KEY_PAGE_DOWN => Some(SwitcherKey::Last),
        _ => None,
    }
}

fn endpoint_search_fits(client: &Rect, search: &Rect) -> bool {
    client.height >= LIVE_ENDPOINT_MIN_CLIENT_HEIGHT && contains_drawn_rect(client, search)
}

fn contains_drawn_rect(outer: &Rect, inner: &Rect) -> bool {
    inner.width > 0
        && inner.height > 0
        && outer.width > 0
        && outer.height > 0
        && inner.x >= outer.x
        && inner.y >= outer.y
        && i64::from(inner.x) + i64::from(inner.width)
            <= i64::from(outer.x) + i64::from(outer.width)
        && i64::from(inner.y) + i64::from(inner.height)
            <= i64::from(outer.y) + i64::from(outer.height)
}

// Leave the complete short ASCII host ahead of the title, which the
// underlying Chromium label can elide at the tail. Never show a partial host.
fn duplicate_title_host<'a>(tab: &'a Tab, live: &[Tab]) -> Option<&'a str> {
    let host = tab.site_host()?;
    (host.len() <= SHORT_HOST_BYTES
        && live
            .iter()
            .any(|other| other.id() != tab.id() && other.title() == tab.title()))
    .then_some(host)
}

// An untrusted title must not redirect the written hostname’s direction.
fn bidi_format(ch: char) -> bool {
    matches!(
        ch,
        '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'
    )
}

pub(super) struct Projection {
    caption: String,
    summary_name: String,
    concept_title: String,
    tab_count: usize,
    pub(super) expanded: bool,
    muted: bool,
    rows: Vec<Row>,
}

struct Row {
    id: TabId,
    caption: String,
    accessible_name: String,
    selected: bool,
}

pub(super) fn project(
    model: &Chrome,
    sound_muted: Option<bool>,
    muted_rows: &[TabId],
) -> Projection {
    let chrome = model.view(u32::MAX);
    let (caption, summary_name) =
        tab_audio::summary(chrome.active_title, chrome.tab_count, sound_muted);
    let switcher = model.switcher_view();
    let expanded = switcher.is_some();
    let rows = switcher.map_or_else(Vec::new, |view| {
        view.results
            .into_iter()
            .map(|tab| {
                let id = tab.id();
                let selected = view.selection == Some(id);
                let muted = muted_rows.contains(&id);
                let host = duplicate_title_host(tab, chrome.visible_tabs);
                let pinned = tab.is_pinned();
                let status = match (pinned, muted) {
                    (true, true) => PINNED_MUTED_RESULT_PREFIX,
                    (true, false) => PINNED_RESULT_PREFIX,
                    (false, true) => MUTED_RESULT_PREFIX,
                    (false, false) => "",
                };
                let site_chars =
                    host.map_or(0, |name| name.len() + ROW_HOST_SEPARATOR.chars().count());
                let title_budget =
                    RESULT_TITLE_CHARS.saturating_sub(status.chars().count() + site_chars);
                let title_chars = || {
                    tab.title()
                        .chars()
                        .filter(|ch| host.is_none() || !bidi_format(*ch))
                };
                let title: String = title_chars().take(title_budget).collect();
                let mut accessible_name: String = title_chars().take(RESULT_TITLE_CHARS).collect();
                if let Some(host) = host {
                    accessible_name.push_str(", site ");
                    accessible_name.push_str(host);
                }
                if muted {
                    accessible_name.push_str(", sound muted");
                }
                if pinned {
                    accessible_name.push_str(", pinned");
                }
                if selected {
                    accessible_name.push_str(", selected");
                }
                let selection_mark = if selected { "› " } else { "" };
                let caption = match host {
                    Some(host) => {
                        format!("\u{200e}{selection_mark}{status}{host}{ROW_HOST_SEPARATOR}{title}")
                    }
                    None => format!("{selection_mark}{status}{title}"),
                };
                Row {
                    id,
                    caption,
                    accessible_name,
                    selected,
                }
            })
            .collect()
    });
    Projection {
        caption,
        summary_name,
        concept_title: chrome.active_title.chars().take(42).collect(),
        tab_count: chrome.tab_count,
        expanded,
        muted: sound_muted == Some(true),
        rows,
    }
}

// Capture only on the first live paint of a picker session. A change
// while open cannot retarget an already rendered control.
enum PinState {
    Closed,
    Armed(Rc<PinPickerTarget>),
    Revoked,
}

#[derive(Clone)]
pub(super) struct Picker {
    summary: LabelButton,
    summary_shape: RowShape,
    concept_summary: LabelButton,
    concept_count: LabelButton,
    work: Rc<WorkPicker>,
    panel: Panel,
    header: Panel,
    search: Textfield,
    recent_status: LabelButton,
    pin: LabelButton,
    pin_state: Rc<RefCell<PinState>>,
    new_tab: LabelButton,
    mode: LabelButton,
    // A visible row never changes URLs as new closes arrive. Tabs rechecks
    // snapshot identities against the live bounded stack before opening.
    recent: Rc<RefCell<Option<Vec<ReopenEntry>>>>,
    recent_clear: Rc<RecentClear>,
    empty: LabelButton,
    results: Vec<ResultControl>,
}

#[derive(Default)]
struct RecentClear {
    tabs: Weak<Tabs>,
    button: RefCell<Option<RecentClearButton>>,
    retired: RefCell<Option<LabelButton>>,
    review: Cell<Option<(ToolbarReceipt, u64)>>,
    revision: Cell<u64>,
    syncing: Cell<bool>,
}

struct RecentClearButton {
    view: LabelButton,
    token: Rc<()>,
}

#[derive(Clone)]
struct ResultControl {
    button: LabelButton,
    shape: RowShape,
    target: Rc<RefCell<Option<ResultTarget>>>,
}

#[derive(Clone)]
enum ResultTarget {
    Open(TabId),
    Recent(ReopenEntry),
}

impl Picker {
    pub(super) fn build(tabs: Weak<Tabs>, capacity: usize) -> Option<Self> {
        let mut summary_delegate = SummaryButton::new(tabs.clone(), SummaryKind::Compact);
        let summary = label_button_create(
            Some(&mut summary_delegate),
            Some(&CefString::from("Search tabs")),
        )?;
        let summary_shape = RowShape::new(&summary)?;
        let mut title_delegate = SummaryButton::new(tabs.clone(), SummaryKind::Title);
        let concept_summary =
            label_button_create(Some(&mut title_delegate), Some(&CefString::from("Start")))?;
        concept_summary.set_focusable(1);
        concept_summary.set_horizontal_alignment(HorizontalAlignment::LEFT);
        concept_summary.set_font_list(Some(&CefString::from("Arial, 11px")));
        concept_titlebar::set_icon(&concept_summary, false);
        let mut count_delegate = SummaryButton::new(tabs.clone(), SummaryKind::Count);
        let concept_count =
            label_button_create(Some(&mut count_delegate), Some(&CefString::from("1")))?;
        concept_count.set_focusable(0);
        // Plain Chromium LabelButton starts with left-aligned content.
        concept_count.set_horizontal_alignment(HorizontalAlignment::CENTER);
        concept_count.set_font_list(Some(&CefString::from("Arial, Bold 11px")));
        let panel = panel_create(None)?;
        panel.set_to_box_layout(Some(&BoxLayoutSettings {
            horizontal: 0,
            between_child_spacing: 4,
            inside_border_insets: Insets {
                top: 4,
                left: 8,
                bottom: 6,
                right: 8,
            },
            cross_axis_alignment: AxisAlignment::STRETCH,
            ..BoxLayoutSettings::default()
        }))?;
        let header = panel_create(None)?;
        let header_layout = header.set_to_box_layout(Some(&BoxLayoutSettings {
            horizontal: 1,
            between_child_spacing: 6,
            cross_axis_alignment: AxisAlignment::STRETCH,
            ..BoxLayoutSettings::default()
        }))?;
        panel.add_child_view(Some(&mut View::from(&header)));

        // Add before the search field so the existing forward order from
        // its programmatic focus and the rightmost Recent control stay put.
        let mut pin_delegate = PickerPinButton::new(tabs.clone());
        let pin = label_button_create(
            Some(&mut pin_delegate),
            Some(&CefString::from("Pin current tab")),
        )?;
        pin.set_focusable(1);
        pin.set_enabled(0);
        pin.set_visible(0);
        header.add_child_view(Some(&mut View::from(&pin)));
        let pin_state = Rc::new(RefCell::new(PinState::Closed));

        let mut search_delegate = SearchEditor::new(tabs.clone());
        let search = textfield_create(Some(&mut search_delegate))?;
        let name = CefString::from("Search titles or sites");
        search.set_accessible_name(Some(&name));
        search.set_placeholder_text(Some(&name));
        let mut search_view = View::from(&search);
        header.add_child_view(Some(&mut search_view));
        header_layout.set_flex_for_view(Some(&mut search_view), 1);

        let mut status_delegate = EmptyStatus::new();
        let recent_status = label_button_create(
            Some(&mut status_delegate),
            Some(&CefString::from("Recently closed")),
        )?;
        recent_status.set_enabled(0);
        recent_status.set_focusable(0);
        recent_status.set_visible(0);
        let mut recent_status_view = View::from(&recent_status);
        header.add_child_view(Some(&mut recent_status_view));
        header_layout.set_flex_for_view(Some(&mut recent_status_view), 1);

        let mut new_tab_delegate = PickerNewTabButton::new(tabs.clone());
        let new_tab =
            label_button_create(Some(&mut new_tab_delegate), Some(&CefString::from("+")))?;
        new_tab.set_accessible_name(Some(&CefString::from("New tab")));
        new_tab.set_focusable(1);
        new_tab.set_enabled(0);
        new_tab.set_visible(0);
        header.add_child_view(Some(&mut View::from(&new_tab)));

        let mut mode_delegate = PickerModeButton::new(tabs.clone());
        let mode = label_button_create(
            Some(&mut mode_delegate),
            Some(&CefString::from("Recently closed")),
        )?;
        mode.set_accessible_name(Some(&CefString::from("Show recently closed tabs")));
        mode.set_focusable(1);
        header.add_child_view(Some(&mut View::from(&mode)));
        let mut results = Vec::with_capacity(capacity);
        for _ in 0..capacity {
            let target = Rc::new(RefCell::new(None));
            let mut result_delegate = ResultButton::new(tabs.clone(), Rc::clone(&target));
            let button =
                label_button_create(Some(&mut result_delegate), Some(&CefString::from("")))?;
            button.set_focusable(1);
            let shape = RowShape::new(&button)?;
            shape.set_visible(false);
            shape.attach(&panel);
            results.push(ResultControl {
                button,
                shape,
                target,
            });
        }
        let mut empty_delegate = EmptyStatus::new();
        let empty = label_button_create(
            Some(&mut empty_delegate),
            Some(&CefString::from("No matching tabs")),
        )?;
        empty.set_enabled(0);
        empty.set_focusable(0);
        empty.set_visible(0);
        panel.add_child_view(Some(&mut View::from(&empty)));
        panel.set_visible(0);
        let work = Rc::new(WorkPicker::new(tabs.clone(), &panel, &header, &new_tab));
        Some(Self {
            summary,
            summary_shape,
            concept_summary,
            concept_count,
            work,
            panel,
            header,
            search,
            recent_status,
            pin,
            pin_state,
            new_tab,
            mode,
            recent: Rc::new(RefCell::new(None)),
            recent_clear: Rc::new(RecentClear {
                tabs,
                ..RecentClear::default()
            }),
            empty,
            results,
        })
    }

    pub(super) fn attach(&self, window: &Window, strip: &Panel) {
        self.summary_shape.attach(strip);
        window.add_child_view(Some(&mut View::from(&self.panel)));
        window.set_accelerator(TOGGLE, KEY_A, 1, 1, 0, 1);
    }

    pub(super) fn concept_titlebar(&self) -> Option<concept_titlebar::Titlebar> {
        concept_titlebar::Titlebar::build(self.concept_summary.clone(), self.concept_count.clone())
    }

    pub(super) fn work(&self) -> Rc<WorkPicker> {
        self.work.clone()
    }

    pub(super) fn reset_query(&self) {
        self.search.set_text(Some(&CefString::from("")));
        self.set_recent(None);
    }

    pub(super) fn recent_mode(&self) -> bool {
        self.recent.borrow().is_some()
    }

    pub(super) fn set_recent(&self, entries: Option<Vec<ReopenEntry>>) {
        self.reset_recent_clear(None);
        let _ = self.recent.replace(entries);
    }

    fn reset_recent_clear(&self, review: Option<(ToolbarReceipt, u64)>) {
        let state = &self.recent_clear;
        state.review.set(review);
        state.revision.set(state.revision.get().saturating_add(1));
        let current = state.button.borrow_mut().take();
        if let Some(current) = current {
            state.retired.replace(Some(current.view));
        }
    }

    pub(super) fn review_recent_clear(&self, receipt: (ToolbarReceipt, u64)) {
        self.reset_recent_clear(Some(receipt));
    }

    pub(super) fn revoke_recent_clear(
        &self,
        window: &Window,
        appearance: ChromeAppearance,
        can_open: bool,
    ) {
        if !self.recent_mode()
            || (self.recent_clear.review.get().is_none()
                && self.recent_clear.button.borrow().is_none())
        {
            return;
        }
        // Invalidate the exact button and every queued action even if the
        // stock Recent list stays open in this inactive native window.
        self.reset_recent_clear(None);
        self.sync_recent_clear(window, self.panel.is_drawn() != 0, appearance, can_open);
        window.layout();
    }

    fn sync_recent_clear(
        &self,
        window: &Window,
        available: bool,
        appearance: ChromeAppearance,
        can_open: bool,
    ) {
        if self.recent_clear.syncing.replace(true) {
            return;
        }
        self.paint_recent_clear(window, available, appearance);
        self.recent_clear.syncing.set(false);
        let empty = self.recent.borrow().as_ref().map(Vec::is_empty);
        if let Some(empty) = empty {
            let status = if self.recent_clear.review.get().is_some() {
                "Clear this window's list only?"
            } else if empty {
                "No recently closed tabs"
            } else if !can_open {
                "Tab limit reached"
            } else {
                "Recently closed"
            };
            let status = CefString::from(status);
            self.recent_status.set_text(Some(&status));
            self.recent_status.set_accessible_name(Some(&status));
            appearance.apply_tab(&self.recent_status, false);
        }
    }

    fn paint_recent_clear(&self, window: &Window, available: bool, appearance: ChromeAppearance) {
        let state = &self.recent_clear;
        let should_show = available
            && window.client_area_bounds_in_screen().width >= RECENT_CLEAR_MIN_WIDTH
            && self
                .recent
                .borrow()
                .as_ref()
                .is_some_and(|entries| !entries.is_empty())
            && state.revision.get() != u64::MAX;
        if !should_show && (state.review.get().is_some() || state.button.borrow().is_some()) {
            self.reset_recent_clear(None);
        }
        let retired = state.retired.borrow_mut().take();
        if let Some(retired) = retired {
            retired.set_enabled(0);
            retired.set_visible(0);
            self.header
                .remove_child_view(Some(&mut View::from(&retired)));
        }
        if !should_show {
            return;
        }
        let existing = state
            .button
            .borrow()
            .as_ref()
            .map(|button| button.view.clone());
        if let Some(existing) = existing {
            appearance.apply_tab(&existing, false);
            return;
        }
        let revision = state.revision.get();
        let mode = View::from(&self.mode);
        let Some(index) = (0..self.header.child_view_count())
            .filter_map(|index| i32::try_from(index).ok())
            .find(|&index| {
                self.header
                    .child_view_at(index)
                    .is_some_and(|child| child.is_same(Some(&mut mode.clone())) != 0)
            })
        else {
            return;
        };
        let token = Rc::new(());
        let mut delegate = RecentClearAction::new(state.tabs.clone(), Rc::clone(&token));
        let name = CefString::from(if state.review.get().is_some() {
            "Confirm clear"
        } else {
            "Clear list"
        });
        let Some(view) = label_button_create(Some(&mut delegate), Some(&name)) else {
            return;
        };
        view.set_accessible_name(Some(&name));
        view.set_tooltip_text(Some(&CefString::from(
            "Recently closed in this window only; open tabs and history stay unchanged",
        )));
        view.set_focusable(1);
        appearance.apply_tab(&view, false);
        if state.revision.get() == revision {
            state.button.replace(Some(RecentClearButton {
                view: view.clone(),
                token,
            }));
            self.header
                .add_child_view_at(Some(&mut View::from(&view)), index);
        }
    }

    pub(super) fn recent_clear_rows(
        &self,
        window: &Window,
        source: &Button,
        token: &Rc<()>,
        receipt: (ToolbarReceipt, u64),
    ) -> Option<(bool, Vec<ReopenEntry>)> {
        if currently_on(ThreadId::UI) == 0
            || window.is_valid() == 0
            || window.is_active() == 0
            || window.is_closed() != 0
            || source.is_valid() == 0
        {
            return None;
        }
        let review = self.recent_clear.review.get();
        let client = window.client_area_bounds_in_screen();
        if client.width < RECENT_CLEAR_MIN_WIDTH
            || self.panel.is_drawn() == 0
            || self.header.is_drawn() == 0
            || source.is_drawn() == 0
            || source.is_enabled() == 0
            || review.is_some_and(|expected| expected != receipt)
            || !contains_drawn_rect(&client, &source.bounds_in_screen())
            || self
                .panel
                .window()?
                .is_same(Some(&mut View::from(window)))
                == 0
            || self.header.is_same(Some(&mut source.parent_view()?)) == 0
        {
            return None;
        }
        let button = {
            let current = self.recent_clear.button.try_borrow().ok()?;
            let current = current.as_ref()?;
            (Rc::ptr_eq(token, &current.token)).then(|| current.view.clone())?
        };
        if button.is_same(Some(&mut View::from(source))) == 0 {
            return None;
        }
        let rows = self.recent.try_borrow().ok()?.as_ref()?.clone();
        if rows.is_empty() || rows.len() > self.results.len() {
            return None;
        }
        for (shown, result) in rows.iter().zip(&self.results) {
            let target = result.target.try_borrow().ok()?.clone();
            if !matches!(target, Some(ResultTarget::Recent(entry)) if entry.same(shown))
                || result.button.is_drawn() == 0
                || !contains_drawn_rect(&client, &result.button.bounds_in_screen())
            {
                return None;
            }
        }
        Some((review.is_some(), rows))
    }

    pub(super) fn owns_live_new_tab(&self, window: &Window, button: &Button) -> bool {
        if self.recent_mode()
            || self.panel.is_drawn() == 0
            || self.new_tab.is_drawn() == 0
            || self.new_tab.is_enabled() == 0
        {
            return false;
        }
        let Some(owner) = self.panel.window() else {
            return false;
        };
        let Some(mut parent) = button.parent_view() else {
            return false;
        };
        owner.is_same(Some(&mut View::from(window))) != 0
            && self.header.is_same(Some(&mut parent)) != 0
            && self.new_tab.is_same(Some(&mut View::from(button))) != 0
    }

    pub(super) fn owns_live_search(&self, window: &Window, field: &Textfield) -> bool {
        self.owns_live_search_input(window, field)
            && endpoint_search_fits(
                &window.client_area_bounds_in_screen(),
                &field.bounds_in_screen(),
            )
    }

    // An owned Search can reserve a key without granting its action if the
    // visible area or authenticated browser subsequently fails a stricter gate.
    pub(super) fn owns_live_search_input(&self, window: &Window, field: &Textfield) -> bool {
        if currently_on(ThreadId::UI) == 0
            || window.is_valid() == 0
            || window.is_active() == 0
            || window.is_closed() != 0
            || self.work.shown()
            || !self.recent.try_borrow().is_ok_and(|mode| mode.is_none())
            || self.panel.is_drawn() == 0
            || field.is_valid() == 0
            || field.is_drawn() == 0
            || field.is_enabled() == 0
            || field.has_focus() == 0
        {
            return false;
        }
        let Some(mut owner) = self.panel.window().map(|owner| View::from(&owner)) else {
            return false;
        };
        let Some(mut panel) = self.header.parent_view() else {
            return false;
        };
        let Some(mut header) = field.parent_view() else {
            return false;
        };
        window.is_same(Some(&mut owner)) != 0
            && self.panel.is_same(Some(&mut panel)) != 0
            && self.header.is_same(Some(&mut header)) != 0
            && self.search.is_same(Some(&mut View::from(field))) != 0
    }

    pub(super) fn live_endpoint_is_drawn(&self, window: &Window, id: TabId) -> bool {
        self.live_result_is_drawn(window, id, false)
    }

    pub(super) fn highlighted_audio_row_is_drawn(&self, window: &Window, id: TabId) -> bool {
        self.live_result_is_drawn(window, id, true)
    }

    fn live_result_is_drawn(&self, window: &Window, id: TabId, must_be_highlighted: bool) -> bool {
        let client = window.client_area_bounds_in_screen();
        let panel = self.panel.bounds_in_screen();
        self.results.iter().any(|result| {
            let is_target = || {
                result.target.try_borrow().is_ok_and(
                    |target| matches!(*target, Some(ResultTarget::Open(tab)) if tab == id),
                )
            };
            if !is_target()
                || result.button.is_valid() == 0
                || result.button.is_drawn() == 0
                || result.button.is_enabled() == 0
            {
                return false;
            }
            let bounds = result.button.bounds_in_screen();
            result.shape.owns(&result.button, &self.panel, window)
                && (!must_be_highlighted || {
                    self.summary_shape
                        .selected_color()
                        .is_some_and(|selected| result.shape.shows_selected(selected))
                })
                && contains_drawn_rect(&panel, &bounds)
                && contains_drawn_rect(&client, &bounds)
                && is_target()
        })
    }

    pub(super) fn sync_pin(
        &self,
        window: &Window,
        tabs: &Tabs,
        expanded: bool,
        work_context: Option<&WorkContext>,
        appearance: ChromeAppearance,
    ) {
        let qualified = expanded && !self.recent_mode() && !self.work.shown();
        let old = self.pin_state.replace(PinState::Revoked);
        let target = match (qualified, old) {
            (true, PinState::Armed(target)) => work_context
                .filter(|context| tabs.pin_picker_target_current(window, context, &target))
                .map(|_| target),
            (true, PinState::Closed) => work_context
                .and_then(|context| tabs.prepare_pin_picker_target(window, context))
                .map(Rc::new),
            _ => None,
        };
        let state = if expanded {
            target.clone().map_or(PinState::Revoked, PinState::Armed)
        } else {
            PinState::Closed
        };
        *self.pin_state.borrow_mut() = state;
        if let Some(target) = &target {
            let label = if target.pin {
                "Pin current tab"
            } else {
                "Unpin current tab"
            };
            let label = CefString::from(label);
            self.pin.set_text(Some(&label));
            self.pin.set_accessible_name(Some(&label));
            appearance.apply_tab(&self.pin, false);
        }
        let show = target.is_some();
        if (self.pin.is_visible() != 0) != show {
            self.pin.set_enabled(i32::from(show));
            self.pin.set_visible(i32::from(show));
            window.layout();
        }
    }

    pub(super) fn revoke_pin_resized(&self, window: &Window) {
        let target = match &*self.pin_state.borrow() {
            PinState::Armed(target) => Rc::clone(target),
            _ => return,
        };
        if !target.same_client_size(window) {
            *self.pin_state.borrow_mut() = PinState::Revoked;
            self.pin.set_enabled(0);
            self.pin.set_visible(0);
            window.layout();
        }
    }

    pub(super) fn owns_pin_button(&self, window: &Window, button: &Button) -> bool {
        if self.recent_mode()
            || self.work.shown()
            || self.panel.is_drawn() == 0
            || self.pin.is_drawn() == 0
            || self.pin.is_enabled() == 0
            || button.is_valid() == 0
        {
            return false;
        }
        let Some(owner) = self.panel.window() else {
            return false;
        };
        let Some(mut parent) = button.parent_view() else {
            return false;
        };
        if owner.is_same(Some(&mut View::from(window))) == 0
            || self.header.is_same(Some(&mut parent)) == 0
            || self.pin.is_same(Some(&mut View::from(button))) == 0
        {
            return false;
        }
        // X11 pointer activation may leave focus in Search; no action can
        // arrive from the page, address bar, another window, or an overlay.
        let mut focus = window.focused_view();
        for _ in 0..4 {
            let Some(mut view) = focus else { return false };
            if self.panel.is_same(Some(&mut view)) != 0 {
                return true;
            }
            focus = view.parent_view();
        }
        false
    }

    pub(super) fn take_pin_target(
        &self,
        window: &Window,
        button: &Button,
    ) -> Option<Rc<PinPickerTarget>> {
        if !self.owns_pin_button(window, button) {
            return None;
        }
        let mut state = self.pin_state.borrow_mut();
        let PinState::Armed(target) = &*state else {
            return None;
        };
        let target = Rc::clone(target);
        *state = PinState::Revoked;
        Some(target)
    }

    pub(super) fn focus_mode(&self) {
        self.mode.request_focus();
    }

    pub(super) fn focus_search(&self) {
        self.search.request_focus();
    }

    pub(super) fn focus_summary(&self) {
        if self.concept_summary.is_drawn() != 0 {
            self.concept_summary.request_focus();
        } else {
            self.summary.request_focus();
        }
    }

    pub(super) fn render(
        &self,
        window: &Window,
        view: &Projection,
        appearance: ChromeAppearance,
        can_open_tab: bool,
        normal_picker: bool,
        work_context: Option<&WorkContext>,
    ) {
        if !view.expanded && self.recent_mode() {
            self.set_recent(None);
        }
        let is_recent = self.recent_mode();
        self.summary
            .set_text(Some(&CefString::from(view.caption.as_str())));
        self.summary
            .set_accessible_name(Some(&CefString::from(view.summary_name.as_str())));
        let summary_highlighted = view.expanded || view.muted;
        appearance.apply_tab(&self.summary, summary_highlighted);
        self.summary_shape.sync(summary_highlighted, true);
        self.concept_summary
            .set_text(Some(&CefString::from(view.concept_title.as_str())));
        self.concept_summary
            .set_accessible_name(Some(&CefString::from(view.summary_name.as_str())));
        self.concept_count
            .set_text(Some(&CefString::from(view.tab_count.to_string().as_str())));
        self.concept_count
            .set_accessible_name(Some(&CefString::from(view.summary_name.as_str())));
        appearance.apply_tab_strip(&self.panel);
        appearance.apply_tab_strip(&self.header);

        self.work.sync(
            work_context.filter(|_| view.expanded && !is_recent),
            appearance,
        );
        let work_shown = self.work.shown();
        if (self.header.is_visible() != 0) == work_shown {
            self.header.set_visible(i32::from(!work_shown));
        }
        if work_shown {
            for result in &self.results {
                result.clear();
            }
            self.empty.set_visible(0);
            // Work is entered only from an already drawn live picker, so
            // the stock panel and its Escape accelerator stay installed.
            window.layout();
            return;
        }

        self.search.set_visible(i32::from(!is_recent));
        self.recent_status.set_visible(i32::from(is_recent));
        self.sync_recent_clear(window, normal_picker && view.expanded, appearance, can_open_tab);
        let show_new_tab = normal_picker && view.expanded && !is_recent;
        self.new_tab.set_visible(i32::from(show_new_tab));
        self.new_tab
            .set_enabled(i32::from(show_new_tab && can_open_tab));
        let hint = if can_open_tab {
            "New tab"
        } else {
            "Tab limit reached"
        };
        self.new_tab.set_tooltip_text(Some(&CefString::from(hint)));
        appearance.apply_tab(&self.new_tab, false);
        let (mode_text, mode_name) = if is_recent {
            ("Open tabs", "Return to open tabs")
        } else {
            ("Recently closed", "Show recently closed tabs")
        };
        self.mode.set_text(Some(&CefString::from(mode_text)));
        self.mode
            .set_accessible_name(Some(&CefString::from(mode_name)));
        appearance.apply_tab(&self.mode, is_recent);

        let compact = !concept_titlebar::fits(window);
        let recent = self.recent.borrow();
        for (index, result) in self.results.iter().enumerate() {
            let (target, caption, accessible_name, selected, enabled) =
                if let Some(entries) = recent.as_deref() {
                    let Some(entry) = entries.get(index) else {
                        result.clear();
                        continue;
                    };
                    let label = entry.label();
                    (
                        ResultTarget::Recent(entry.clone()),
                        format!("{}. {label}", index + 1),
                        format!("Reopen item {}: {label}", index + 1),
                        false,
                        can_open_tab,
                    )
                } else {
                    let Some(row) = view.rows.get(index) else {
                        result.clear();
                        continue;
                    };
                    (
                        ResultTarget::Open(row.id),
                        row.caption.clone(),
                        row.accessible_name.clone(),
                        row.selected,
                        true,
                    )
                };
            let _ = result.target.replace(Some(target));
            result
                .button
                .set_text(Some(&CefString::from(caption.as_str())));
            result
                .button
                .set_accessible_name(Some(&CefString::from(accessible_name.as_str())));
            result.button.set_enabled(i32::from(enabled));
            appearance.apply_tab(&result.button, selected);
            result.shape.sync(selected, compact);
            result.shape.set_visible(view.expanded);
        }
        appearance.apply_tab(&self.empty, false);
        self.empty.set_visible(i32::from(
            view.expanded && !is_recent && view.rows.is_empty(),
        ));

        let changed = (self.panel.is_visible() != 0) != view.expanded;
        self.panel.set_visible(i32::from(view.expanded));
        if changed {
            if view.expanded {
                window.set_accelerator(ESCAPE_PICKER, KEY_ESCAPE, 0, 0, 0, 1);
            } else {
                window.remove_accelerator(ESCAPE_PICKER);
            }
        }
        if changed || view.expanded {
            window.layout();
        }
    }
}

#[derive(Clone, Copy)]
enum SummaryKind {
    Compact,
    Title,
    Count,
}

wrap_button_delegate! {
    struct SummaryButton {
        tabs: Weak<Tabs>,
        kind: SummaryKind,
    }

    impl ViewDelegate {
        fn preferred_size(&self, view: Option<&mut View>) -> Size {
            match self.kind {
                SummaryKind::Compact => Size { width: SUMMARY_WIDTH, height: 30 },
                SummaryKind::Title => {
                    let characters = view
                        .and_then(|view| view.as_button())
                        .and_then(|button| button.as_label_button())
                        .map_or(0, |label| CefString::from(&label.text()).to_string().chars().count());
                    let width = concept_titlebar::summary_button_width(characters);
                    Size { width, height: 26 }
                }
                SummaryKind::Count => Size {
                    width: concept_titlebar::COUNT_BADGE_SIZE,
                    height: concept_titlebar::COUNT_BADGE_SIZE,
                },
            }
        }
    }

    impl ButtonDelegate {
        fn on_button_pressed(&self, button: Option<&mut Button>) {
            if let (Some(tabs), Some(button)) = (self.tabs.upgrade(), button)
                && button.is_drawn() != 0
                && let Some(window) = button.window()
            {
                tabs.toggle_switcher(&window);
            }
        }
    }
}

impl ResultControl {
    fn clear(&self) {
        let _ = self.target.borrow_mut().take();
        self.button.set_text(Some(&CefString::from("")));
        self.button.set_accessible_name(Some(&CefString::from("")));
        self.shape.set_visible(false);
    }
}

wrap_button_delegate! {
    struct PickerNewTabButton {
        tabs: Weak<Tabs>,
    }

    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: NEW_TAB_WIDTH, height: 34 }
        }
    }

    impl ButtonDelegate {
        fn on_button_pressed(&self, button: Option<&mut Button>) {
            let (Some(tabs), Some(button)) = (self.tabs.upgrade(), button) else { return };
            if currently_on(ThreadId::UI) == 0 || button.is_valid() == 0 {
                return;
            }
            let Some(window) = button.window() else { return };
            tabs.new_tab_from_live_picker(&window, button);
        }
    }
}

wrap_button_delegate! {
    struct PickerPinButton {
        tabs: Weak<Tabs>,
    }

    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: PIN_WIDTH, height: 34 }
        }
    }

    impl ButtonDelegate {
        fn on_button_pressed(&self, button: Option<&mut Button>) {
            if currently_on(ThreadId::UI) == 0 {
                return;
            }
            if let (Some(tabs), Some(button)) = (self.tabs.upgrade(), button)
                && let Some(window) = button.window()
            {
                tabs.pin_from_live_picker(&window, button);
            }
        }
    }
}

wrap_button_delegate! {
    struct PickerModeButton {
        tabs: Weak<Tabs>,
    }

    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: 120, height: 34 }
        }
    }

    impl ButtonDelegate {
        fn on_button_pressed(&self, button: Option<&mut Button>) {
            if let (Some(tabs), Some(window)) =
                (self.tabs.upgrade(), button.and_then(|button| button.window()))
            {
                tabs.toggle_recent_picker(&window);
            }
        }
    }
}

wrap_button_delegate! {
    struct RecentClearAction {
        tabs: Weak<Tabs>,
        token: Rc<()>,
    }

    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: RECENT_CLEAR_WIDTH, height: 34 }
        }
    }

    impl ButtonDelegate {
        fn on_button_pressed(&self, button: Option<&mut Button>) {
            let (Some(tabs), Some(button)) = (self.tabs.upgrade(), button) else { return };
            let Some(window) = button.window() else { return };
            let Some(receipt) = tabs.recent_clear_source(&window) else { return };
            let mut task = FinishRecentClear::new(
                Rc::downgrade(&tabs), window, button.clone(), Rc::clone(&self.token), receipt,
            );
            let _ = post_task(ThreadId::UI, Some(&mut task));
        }
    }
}

wrap_task! {
    struct FinishRecentClear {
        tabs: Weak<Tabs>,
        window: Window,
        source: Button,
        token: Rc<()>,
        receipt: (ToolbarReceipt, u64),
    }

    impl Task {
        fn execute(&self) {
            if let Some(tabs) = self.tabs.upgrade() {
                tabs.finish_recent_clear(&self.window, &self.source, &self.token, self.receipt);
            }
        }
    }
}

wrap_button_delegate! {
    struct ResultButton {
        tabs: Weak<Tabs>,
        target: Rc<RefCell<Option<ResultTarget>>>,
    }

    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            let height = if matches!(&*self.target.borrow(), Some(ResultTarget::Recent(_))) {
                24
            } else {
                28
            };
            Size { width: 240, height }
        }
    }

    impl ButtonDelegate {
        fn on_button_pressed(&self, button: Option<&mut Button>) {
            let Some(button) = button else { return };
            if button.is_enabled() == 0 || button.is_visible() == 0 {
                return;
            }
            let target = self.target.borrow().clone();
            if let (Some(tabs), Some(window), Some(target)) =
                (self.tabs.upgrade(), button.window(), target)
            {
                match target {
                    ResultTarget::Open(id) => tabs.choose_switcher_result(&window, id),
                    ResultTarget::Recent(entry) => tabs.choose_recent_result(&window, &entry),
                }
            }
        }
    }
}

// CEF requires a non-null ButtonDelegate even for a disabled LabelButton.
wrap_button_delegate! {
    struct EmptyStatus {}

    impl ViewDelegate {}
    impl ButtonDelegate {}
}

// Modifiers belong to the native editor, not the row picker. Escape is
// still the existing cancel command; endpoints and audio are handled earlier.
fn search_picker_key(event: &KeyEvent) -> Option<SwitcherKey> {
    const TEXT_MODIFIERS: u32 = EventFlags::CEF_EVENTFLAG_SHIFT_DOWN.0
        | EventFlags::CEF_EVENTFLAG_CONTROL_DOWN.0
        | EventFlags::CEF_EVENTFLAG_ALT_DOWN.0
        | EventFlags::CEF_EVENTFLAG_COMMAND_DOWN.0
        | EventFlags::CEF_EVENTFLAG_ALTGR_DOWN.0;
    if event.windows_key_code == KEY_ESCAPE {
        return Some(SwitcherKey::Cancel);
    }
    if event.is_system_key != 0 || event.modifiers & TEXT_MODIFIERS != 0 {
        return None;
    }
    match event.windows_key_code {
        KEY_UP => Some(SwitcherKey::Previous),
        KEY_DOWN => Some(SwitcherKey::Next),
        KEY_ENTER => Some(SwitcherKey::Confirm),
        _ => None,
    }
}

fn search_picker_key_can_act(key: SwitcherKey, event: &KeyEvent) -> bool {
    // An initial Enter can be absorbed by an empty picker or received by
    // another view. Its repeat must not accept a later Search selection.
    key != SwitcherKey::Confirm || event.modifiers & EventFlags::CEF_EVENTFLAG_IS_REPEAT.0 == 0
}

wrap_textfield_delegate! {
    struct SearchEditor {
        tabs: Weak<Tabs>,
    }

    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: 120, height: 34 }
        }
    }

    impl TextfieldDelegate {
        fn on_after_user_action(&self, textfield: Option<&mut Textfield>) {
            let (Some(tabs), Some(field)) = (self.tabs.upgrade(), textfield) else { return };
            let Some(window) = field.window() else { return };
            let raw = CefString::from(&field.text()).to_string();
            let query: String = raw.chars().take(MAX_QUERY_CHARS).collect();
            if query.len() != raw.len() {
                field.set_text(Some(&CefString::from(query.as_str())));
            }
            tabs.update_switcher_query(&window, &query);
        }

        fn on_key_event(&self, textfield: Option<&mut Textfield>, event: Option<&KeyEvent>) -> i32 {
            let (Some(tabs), Some(field), Some(event)) =
                (self.tabs.upgrade(), textfield, event)
            else {
                return 0;
            };
            if field.has_focus() == 0
                || !matches!(event.type_, KeyEventType::RAWKEYDOWN | KeyEventType::KEYDOWN)
            {
                return 0;
            }
            if let Some(action) = tab_audio::live_search_shortcut(event) {
                let Some(window) = field.window() else { return 0 };
                return i32::from(tabs.live_search_audio_key(&window, field, action));
            }
            if let Some(endpoint) = live_search_endpoint_key(event) {
                let Some(window) = field.window() else { return 0 };
                return i32::from(tabs.jump_live_search_endpoint(&window, field, endpoint));
            }
            let Some(key) = search_picker_key(event) else { return 0 };
            let Some(window) = field.window() else { return 0 };
            if !search_picker_key_can_act(key, event) {
                return 1;
            }
            i32::from(tabs.switcher_key(&window, key))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modified_picker_arrows_and_enter_stay_with_search_editing() {
        for (code, expected) in [
            (KEY_UP, SwitcherKey::Previous),
            (KEY_DOWN, SwitcherKey::Next),
            (KEY_ENTER, SwitcherKey::Confirm),
        ] {
            for kind in [KeyEventType::RAWKEYDOWN, KeyEventType::KEYDOWN] {
                let mut event = KeyEvent {
                    type_: kind,
                    windows_key_code: code,
                    ..KeyEvent::default()
                };
                let keypad = EventFlags::CEF_EVENTFLAG_IS_KEY_PAD.0;
                let repeat = EventFlags::CEF_EVENTFLAG_IS_REPEAT.0;
                for admitted in [0, keypad, repeat, keypad | repeat] {
                    event.modifiers = admitted;
                    assert_eq!(search_picker_key(&event), Some(expected));
                    let can_act = expected != SwitcherKey::Confirm || admitted & repeat == 0;
                    assert_eq!(search_picker_key_can_act(expected, &event), can_act);
                }
                for modifier in [
                    EventFlags::CEF_EVENTFLAG_SHIFT_DOWN.0,
                    EventFlags::CEF_EVENTFLAG_CONTROL_DOWN.0,
                    EventFlags::CEF_EVENTFLAG_ALT_DOWN.0,
                    EventFlags::CEF_EVENTFLAG_COMMAND_DOWN.0,
                    EventFlags::CEF_EVENTFLAG_ALTGR_DOWN.0,
                ] {
                    event.modifiers = modifier;
                    assert_eq!(search_picker_key(&event), None);
                    event.modifiers |= keypad | repeat;
                    assert_eq!(search_picker_key(&event), None);
                }
                event.modifiers = 0;
                event.is_system_key = 1;
                assert_eq!(search_picker_key(&event), None);
            }
        }
    }

    #[test]
    fn picker_escape_and_the_dedicated_endpoint_path_are_unchanged() {
        let mut event = KeyEvent {
            type_: KeyEventType::RAWKEYDOWN,
            windows_key_code: KEY_ESCAPE,
            is_system_key: 1,
            modifiers: EventFlags::CEF_EVENTFLAG_SHIFT_DOWN.0
                | EventFlags::CEF_EVENTFLAG_ALT_DOWN.0,
            ..KeyEvent::default()
        };
        assert_eq!(search_picker_key(&event), Some(SwitcherKey::Cancel));
        event.is_system_key = 0;
        event.modifiers = 0;
        for code in [KEY_PAGE_UP, KEY_PAGE_DOWN] {
            event.windows_key_code = code;
            assert_eq!(search_picker_key(&event), None);
            assert!(live_search_endpoint_key(&event).is_some());
        }
    }

    #[test]
    fn endpoint_keys_require_bare_nonrepeating_raw_press() {
        for (code, endpoint) in [
            (KEY_PAGE_UP, SwitcherKey::First),
            (KEY_PAGE_DOWN, SwitcherKey::Last),
        ] {
            let mut event = KeyEvent {
                type_: KeyEventType::RAWKEYDOWN,
                windows_key_code: code,
                ..Default::default()
            };
            assert_eq!(live_search_endpoint_key(&event), Some(endpoint));
            for blocked in [
                EventFlags::CEF_EVENTFLAG_ALT_DOWN,
                EventFlags::CEF_EVENTFLAG_ALTGR_DOWN,
                EventFlags::CEF_EVENTFLAG_SHIFT_DOWN,
                EventFlags::CEF_EVENTFLAG_CONTROL_DOWN,
                EventFlags::CEF_EVENTFLAG_COMMAND_DOWN,
                EventFlags::CEF_EVENTFLAG_IS_KEY_PAD,
                EventFlags::CEF_EVENTFLAG_IS_REPEAT,
            ] {
                event.modifiers = blocked.0;
                assert_eq!(live_search_endpoint_key(&event), None);
            }
            event.modifiers = 0;
            event.is_system_key = 1;
            assert_eq!(live_search_endpoint_key(&event), None);
            event.is_system_key = 0;
            for phase in [
                KeyEventType::KEYDOWN,
                KeyEventType::KEYUP,
                KeyEventType::CHAR,
            ] {
                event.type_ = phase;
                assert_eq!(live_search_endpoint_key(&event), None);
            }
        }
        for code in [32, 35, 36] {
            // Space, End, Home stay with the editor.
            assert_eq!(
                live_search_endpoint_key(&KeyEvent {
                    type_: KeyEventType::RAWKEYDOWN,
                    windows_key_code: code,
                    ..Default::default()
                }),
                None
            );
        }
    }

    #[test]
    fn endpoint_keys_only_change_the_matching_highlight() {
        let mut model = Chrome::default();
        let first = model.open_tab("Amber Signal").unwrap();
        model.open_tab("Boreal").unwrap();
        let middle = model.open_tab("Cedar Signal").unwrap();
        model.open_tab("Dahlia").unwrap();
        let last = model.open_tab("Elm Signal").unwrap();
        let current = model.open_tab("Fawn").unwrap();
        model.open_switcher();
        assert!(model.set_switcher_query("Signal"));
        let picker = model.switcher_view().unwrap();
        assert_eq!(
            picker
                .results
                .iter()
                .map(|row| row.id())
                .collect::<Vec<_>>(),
            [first, middle, last]
        );
        assert!(model.switcher_key(SwitcherKey::Last));
        assert_eq!(model.switcher_view().unwrap().selection, Some(last));
        assert_eq!(model.view(u32::MAX).active, Some(current));
        assert!(model.switcher_key(SwitcherKey::First));
        assert_eq!(model.switcher_view().unwrap().selection, Some(first));
        assert_eq!(model.switcher_view().unwrap().query, "Signal");
        assert_eq!(model.view(u32::MAX).active, Some(current));
        assert!(model.set_switcher_query("Fawn"));
        assert!(model.switcher_key(SwitcherKey::Last));
        assert_eq!(model.switcher_view().unwrap().selection, Some(current));
        assert!(model.set_switcher_query("No match"));
        assert!(!model.switcher_key(SwitcherKey::First));
        assert_eq!(model.view(u32::MAX).active, Some(current));
        assert_eq!(model.switcher_view().unwrap().query, "No match");
    }

    #[test]
    fn endpoint_search_needs_height_even_when_the_field_fully_fits() {
        let client = Rect {
            x: -12,
            y: 20,
            width: 720,
            height: 352,
        };
        let search = Rect {
            x: 8,
            y: 105,
            width: 200,
            height: 34,
        };
        for height in [300, 351] {
            let short = Rect { height, ..client };
            assert!(contains_drawn_rect(&short, &search));
            assert!(!endpoint_search_fits(&short, &search));
        }
        assert!(endpoint_search_fits(&client, &search));
        assert!(endpoint_search_fits(
            &Rect {
                height: 620,
                ..client
            },
            &search
        ));
        assert!(!endpoint_search_fits(&client, &Rect { y: 350, ..search }));
    }

    #[test]
    fn endpoint_must_fit_inside_the_entire_picker_and_client() {
        let client = Rect {
            x: -12,
            y: 20,
            width: 720,
            height: 300,
        };
        let picker = Rect {
            x: -12,
            y: 102,
            width: 720,
            height: 230,
        };
        let full_row = Rect {
            x: -4,
            y: 288,
            width: 704,
            height: 28,
        };
        assert!(contains_drawn_rect(&picker, &full_row));
        assert!(contains_drawn_rect(&client, &full_row));
        for clipped in [
            Rect { y: 304, ..full_row },
            Rect {
                width: 713,
                ..full_row
            },
            Rect {
                height: 0,
                ..full_row
            },
            Rect { x: -15, ..full_row },
        ] {
            assert!(!contains_drawn_rect(&client, &clipped));
        }
        assert!(!contains_drawn_rect(&picker, &Rect { y: 100, ..full_row }));
    }

    #[test]
    fn summary_is_compact_and_keeps_the_local_tab_count() {
        let mut model = Chrome::default();
        model.open_tab("Fixture one").unwrap();
        model
            .open_tab("A second fixture with a long title")
            .unwrap();

        let view = project(&model, None, &[]);
        assert_eq!(view.caption, "A second fixture wit · 2 tabs");
        assert!(
            view.summary_name
                .contains("A second fixture with a long title")
        );
        assert!(!view.expanded);
        assert!(view.rows.is_empty());
    }

    #[test]
    fn exact_duplicate_titles_keep_short_verified_hosts_even_when_filtered() {
        let mut model = Chrome::default();
        let duplicate_title = "Shared \u{202e}title";
        let a = model.open_tab(duplicate_title).unwrap();
        let b = model.open_tab(duplicate_title).unwrap();
        let hostless = model.open_tab(duplicate_title).unwrap();
        let unique = model.open_tab("Unique title").unwrap();
        assert!(model.set_site_host(a, Some("127.0.0.1")));
        assert!(model.set_site_host(b, Some("localhost")));
        assert!(model.set_site_host(unique, Some("guard.test")));
        model.open_switcher();

        let both = project(&model, None, &[a]);
        assert_eq!(
            both.rows[0].caption,
            "\u{200e}Muted · 127.0.0.1 · Shared title"
        );
        assert_eq!(
            both.rows[0].accessible_name,
            "Shared title, site 127.0.0.1, sound muted"
        );
        assert_eq!(both.rows[1].caption, "\u{200e}localhost · Shared title");
        assert_eq!(both.rows[2].id, hostless);
        assert_eq!(both.rows[2].caption, duplicate_title);
        assert_eq!(both.rows[3].caption, "› Unique title");
        assert!(!both.rows[3].accessible_name.contains("guard.test"));

        assert!(model.set_switcher_query("localhost"));
        let one = project(&model, None, &[]);
        assert_eq!(one.rows.len(), 1);
        assert_eq!(one.rows[0].id, b);
        assert_eq!(one.rows[0].caption, "\u{200e}› localhost · Shared title");
        assert_eq!(
            one.rows[0].accessible_name,
            "Shared title, site localhost, selected"
        );
        assert_eq!(model.view(u32::MAX).active, Some(unique));

        assert!(model.set_switcher_query(""));
        assert!(model.set_site_host(b, None));
        assert!(model.set_site_host(a, Some("verylongsubdomain.example")));
        let none = project(&model, None, &[]);
        assert!(none.rows[0].caption.ends_with(duplicate_title));
        assert!(!none.rows[0].caption.contains("verylong"));
        assert!(!none.rows[0].accessible_name.contains("site "));
        assert!(!none.rows[1].caption.contains("localhost"));
    }

    #[test]
    fn pinned_row_reports_visible_state_without_changing_title_matching() {
        let mut model = Chrome::default();
        let other = model.open_tab("Other tab").unwrap();
        let current = model.open_tab("Current tab").unwrap();
        let owner = std::num::NonZeroU64::new(1).unwrap();
        let plan = model.plan_active_pin(owner, true).unwrap().unwrap();
        assert!(model.commit_active_pin(owner, &plan));
        model.open_switcher();

        let view = project(&model, None, &[]);
        assert_eq!(view.rows[0].id, current);
        assert_eq!(view.rows[0].caption, "› Pinned · Current tab");
        assert_eq!(
            view.rows[0].accessible_name,
            "Current tab, pinned, selected"
        );
        assert_eq!(view.rows[1].id, other);
        assert_eq!(view.rows[1].caption, "Other tab");
        assert_eq!(view.rows[1].accessible_name, "Other tab");
        assert!(model.set_switcher_query("pinned"));
        assert!(project(&model, None, &[]).rows.is_empty());
        assert!(model.set_switcher_query("current"));
        assert_eq!(project(&model, None, &[]).rows[0].id, current);
    }

    #[test]
    fn pinned_muted_duplicate_keeps_host_title_and_accessible_identity() {
        let mut model = Chrome::default();
        let title = format!("Harbor Alpha {}", "W".repeat(90));
        let first = model.open_tab(&title).unwrap();
        let owner = std::num::NonZeroU64::new(1).unwrap();
        let plan = model.plan_active_pin(owner, true).unwrap().unwrap();
        assert!(model.commit_active_pin(owner, &plan));
        let peer = model.open_tab(&title).unwrap();
        assert!(model.set_site_host(first, Some("127.0.0.1")));
        assert!(model.set_site_host(peer, Some("localhost")));
        model.open_switcher();

        let view = project(&model, None, &[first]);
        let marked = &view.rows[0];
        assert_eq!(marked.id, first);
        assert!(!marked.selected);
        let marked_prefix = "\u{200e}Pinned, muted · 127.0.0.1 · Harbor Alpha ";
        assert!(marked.caption.starts_with(marked_prefix));
        assert!(marked.caption.chars().count() <= RESULT_TITLE_CHARS + 1);
        assert_eq!(
            marked.accessible_name,
            format!(
                "{}, site 127.0.0.1, sound muted, pinned",
                title.chars().take(RESULT_TITLE_CHARS).collect::<String>()
            )
        );
        assert_eq!(view.rows[1].id, peer);
        let peer_prefix = "\u{200e}› localhost · Harbor Alpha ";
        assert!(view.rows[1].caption.starts_with(peer_prefix));
    }

    #[test]
    fn mute_markers_follow_live_row_ids_independently_of_selection() {
        let mut model = Chrome::default();
        let a = model.open_tab("Fixture A").unwrap();
        let b = model.open_tab("Fixture B").unwrap();
        model.open_switcher();

        let view = project(&model, Some(false), &[a]);
        assert!(!view.muted, "the active summary is not the background row");
        assert_eq!(view.rows[0].id, a);
        assert_eq!(view.rows[0].caption, "Muted · Fixture A");
        assert_eq!(view.rows[0].accessible_name, "Fixture A, sound muted");
        assert_eq!(view.rows[1].id, b);
        assert_eq!(view.rows[1].caption, "› Fixture B");
        assert_eq!(view.rows[1].accessible_name, "Fixture B, selected");

        model.set_switcher_query("Fixture A");
        let view = project(&model, Some(false), &[a]);
        assert_eq!(view.rows.len(), 1);
        assert_eq!(view.rows[0].caption, "› Muted · Fixture A");
        assert_eq!(
            view.rows[0].accessible_name,
            "Fixture A, sound muted, selected"
        );
        assert_eq!(model.view(u32::MAX).active, Some(b));

        let view = project(&model, Some(false), &[]);
        assert_eq!(view.rows[0].caption, "› Fixture A");
        assert_eq!(view.rows[0].accessible_name, "Fixture A, selected");
    }

    #[test]
    fn a_long_title_leaves_room_for_a_muted_marker() {
        let mut model = Chrome::default();
        let id = model.open_tab(&"W".repeat(100)).unwrap();
        model.open_switcher();
        let view = project(&model, Some(true), &[id]);
        let row = &view.rows[0];
        assert!(row.caption.starts_with("› Muted · "));
        assert!(row.caption.chars().count() <= RESULT_TITLE_CHARS + 2);
        assert!(
            row.accessible_name
                .starts_with(&"W".repeat(RESULT_TITLE_CHARS))
        );
        assert!(row.accessible_name.ends_with(", sound muted, selected"));
    }

    #[test]
    fn filtered_projection_selects_a_result_without_activating_it() {
        let mut model = Chrome::default();
        let first = model.open_tab("Navigation fixture").unwrap();
        let second = model.open_tab("Current fixture").unwrap();
        model.open_switcher();
        assert!(model.set_switcher_query("navigation"));

        let view = project(&model, None, &[]);
        assert!(view.expanded);
        assert_eq!(view.rows.len(), 1);
        assert_eq!(view.rows[0].id, first);
        assert!(view.rows[0].selected);
        assert_eq!(model.view(u32::MAX).active, Some(second));
        assert!(model.set_switcher_query("not present"));
        assert!(project(&model, None, &[]).rows.is_empty());
    }

    #[test]
    fn the_picker_search_reaches_every_live_tab() {
        let mut model = Chrome::default();
        let names = ["Amber", "Blue", "Cyan", "Gold", "Rose", "Violet"];
        for name in names {
            model.open_tab(name).unwrap();
        }
        model.open_switcher();
        assert_eq!(project(&model, None, &[]).rows.len(), 6);
        for name in names {
            assert!(model.set_switcher_query(name));
            let view = project(&model, None, &[]);
            assert_eq!(view.rows.len(), 1);
            assert!(view.rows[0].accessible_name.starts_with(name));
        }
    }
}
