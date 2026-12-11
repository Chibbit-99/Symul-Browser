//! Inline display of an already-verified, ephemeral snapshot.
//! This panel never calls CEF navigation/history or exposes a row action.

use std::{
    cell::{Cell, OnceCell, RefCell},
    rc::{Rc, Weak},
};

use cef::sys::cef_event_flags_t as EventFlags;
use cef::*;
use symul_library_model::tab_history::{MAX_QUERY_BYTES, Snapshot, Visit};

pub(super) const CLOSE_HISTORY: i32 = 820;
const PANEL: i32 = 821;
const FILTER: i32 = 822;
const DONE: i32 = 823;
const PREVIOUS: i32 = 824;
const NEXT: i32 = 825;
const STATUS: i32 = 826;
const GROUP_MODE: i32 = 827;
const CLEAR_FILTER: i32 = 828;
const ORDER: i32 = 829;
const ORDER_WIDTH: i32 = 100;
// Keep the entire existing 320px filter row budget, including Clear, plus
// the optional native order control and the extra 6px inter-control gap.
const ORDER_MIN_WIDTH: i32 = 320 + ORDER_WIDTH + 6;
const GROUP_ROWS: [i32; PAGE_ROWS] = [830, 831, 832];
const KEY_ESCAPE: i32 = 27;
const KEY_ENTER: i32 = 13;
const KEY_PAGE_UP: i32 = 33;
const KEY_PAGE_DOWN: i32 = 34;
const PAGE_ROWS: usize = 3;
const HISTORY_HEADING: &str = "This tab’s history";

#[derive(Clone)]
pub(super) struct HistoryPanel {
    driver: Rc<Driver>,
}

struct Driver {
    controls: OnceCell<Controls>,
    session: RefCell<Option<Session>>,
    epoch: Cell<u64>,
    deferred_blur: Cell<Option<u64>>,
    resetting: Cell<bool>,
    restore_menu_focus: Box<dyn Fn(&Window)>,
}

struct Controls {
    panel: Panel,
    heading: LabelButton,
    filter_row: Panel,
    input: Textfield,
    clear_filter: LabelButton,
    order: LabelButton,
    done: LabelButton,
    previous: LabelButton,
    next: LabelButton,
    status: LabelButton,
    rows: [LabelButton; PAGE_ROWS],
    group_mode: LabelButton,
    groups: [LabelButton; PAGE_ROWS],
}

#[derive(Default)]
enum Mode {
    #[default]
    Chronological,
    Sites,
    Site {
        host: String,
        return_page: usize,
    },
}

impl Mode {
    fn label(&self) -> &'static str {
        match self {
            Self::Chronological => "By site",
            Self::Sites => "In order",
            Self::Site { .. } => "All sites",
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum RowOrder {
    #[default]
    Newest,
    Oldest,
}

impl RowOrder {
    fn action_label(self) -> &'static str {
        match self {
            Self::Newest => "Oldest first",
            Self::Oldest => "Newest first",
        }
    }
}

struct Session {
    snapshot: Option<Snapshot>,
    query: Option<String>,
    page: usize,
    mode: Mode,
    order: RowOrder,
}

#[derive(Debug, PartialEq, Eq)]
enum FilterEdit {
    Unchanged,
    Changed,
    Rejected,
}

impl Session {
    fn edit_filter(&mut self, accepted: Option<String>) -> FilterEdit {
        // CEF reports selection/caret movements as user actions even when the
        // accepted text has not changed. They do not start a new search.
        if accepted.is_some() && accepted == self.query {
            return FilterEdit::Unchanged;
        }
        let update = if accepted.is_some() {
            FilterEdit::Changed
        } else {
            FilterEdit::Rejected
        };
        self.query = accepted;
        self.reset_filter_page();
        update
    }

    fn reset_filter_page(&mut self) {
        self.page = 0;
        // A changed filter changes the group list as well as this site's rows.
        if let Mode::Site { return_page, .. } = &mut self.mode {
            *return_page = 0;
        }
    }

    fn choose_site(&mut self, index: usize) -> bool {
        if !matches!(self.mode, Mode::Sites) || index >= PAGE_ROWS {
            return false;
        }
        let Some(host) = self
            .snapshot
            .as_ref()
            .zip(self.query.as_deref())
            .and_then(|(snapshot, query)| snapshot.filter(query).ok())
            .and_then(|matches| {
                let groups = group_sites(&matches);
                let slot = self.page.checked_mul(PAGE_ROWS)?.checked_add(index)?;
                groups.get(slot).map(|group| group.site.to_owned())
            })
        else {
            return false;
        };
        self.mode = Mode::Site {
            host,
            return_page: self.page,
        };
        self.page = 0;
        true
    }

    fn toggle_group_mode(&mut self) {
        let (mode, page) = match &self.mode {
            Mode::Chronological => (Mode::Sites, 0),
            Mode::Sites => (Mode::Chronological, 0),
            Mode::Site { return_page, .. } => (Mode::Sites, *return_page),
        };
        self.mode = mode;
        self.page = page;
    }

    fn site_heading(&self) -> Option<&str> {
        match (&self.snapshot, &self.mode) {
            (Some(_), Mode::Site { host, .. }) => Some(host),
            _ => None,
        }
    }

    fn can_sort(&self) -> bool {
        matches!(self.mode, Mode::Chronological)
            && self
                .snapshot
                .as_ref()
                .zip(self.query.as_deref())
                .and_then(|(snapshot, query)| snapshot.filter(query).ok())
                .is_some_and(|rows| rows.len() >= 2)
    }

    fn toggle_order(&mut self) -> bool {
        if !self.can_sort() {
            return false;
        }
        self.order = match self.order {
            RowOrder::Newest => RowOrder::Oldest,
            RowOrder::Oldest => RowOrder::Newest,
        };
        self.page = 0;
        true
    }

    fn restore_compact_order(&mut self) {
        if self.order == RowOrder::Oldest {
            self.order = RowOrder::Newest;
            if matches!(self.mode, Mode::Chronological) {
                self.page = 0;
            }
        }
    }

    fn can_clear_filter(&self) -> bool {
        self.snapshot.is_some() && self.query.as_deref() != Some("")
    }

    fn clear_filter(&mut self) -> bool {
        if !self.can_clear_filter() {
            return false;
        }
        self.query = Some(String::new());
        self.reset_filter_page();
        true
    }
}

#[derive(Debug, PartialEq, Eq)]
struct SiteGroup<'a> {
    site: &'a str,
    count: usize,
}

fn group_sites<'a>(matches: &[&'a Visit]) -> Vec<SiteGroup<'a>> {
    let mut groups: Vec<SiteGroup<'a>> = Vec::new();
    for row in matches {
        let site = row.site();
        if let Some(group) = groups.iter_mut().find(|group| group.site == site) {
            group.count += 1;
        } else {
            groups.push(SiteGroup { site, count: 1 });
        }
    }
    groups
}

struct Projection {
    status: String,
    rows: [Option<String>; PAGE_ROWS],
    groups: [Option<String>; PAGE_ROWS],
    can_filter: bool,
    can_previous: bool,
    can_next: bool,
}

impl Projection {
    fn message(status: &str, can_filter: bool) -> Self {
        Self {
            status: status.to_owned(),
            rows: Default::default(),
            groups: Default::default(),
            can_filter,
            can_previous: false,
            can_next: false,
        }
    }

    fn for_session(session: &mut Session) -> Self {
        let Some(snapshot) = &session.snapshot else {
            return Self::message("History unavailable for this page", false);
        };
        let Some(query) = &session.query else {
            return Self::message("Filter not accepted", true);
        };
        let Ok(mut matches) = snapshot.filter(query) else {
            return Self::message("Filter not accepted", true);
        };
        if let Mode::Site { host, .. } = &session.mode {
            matches.retain(|row| row.site() == host.as_str());
        }
        if matches.is_empty() {
            return if query.trim().is_empty() {
                Self::message("No earlier pages to show", false)
            } else {
                Self::message("0 matches", true)
            };
        }
        if matches!(session.mode, Mode::Sites) {
            let groups = group_sites(&matches);
            let count = groups.len();
            let pages = count.div_ceil(PAGE_ROWS);
            session.page = session.page.min(pages - 1);
            let label = format!("Sites found: {count}");
            return Self {
                status: if pages == 1 {
                    label
                } else {
                    format!("{label} · {}/{}", session.page + 1, pages)
                },
                rows: Default::default(),
                groups: std::array::from_fn(|index| {
                    let group = groups.get(session.page * PAGE_ROWS + index)?;
                    let unit = if group.count == 1 { "page" } else { "pages" };
                    Some(format!("{} · {} {unit}", group.site, group.count))
                }),
                can_filter: true,
                can_previous: session.page > 0,
                can_next: session.page + 1 < pages,
            };
        }
        if matches!(session.mode, Mode::Chronological) && session.order == RowOrder::Oldest {
            matches.reverse();
        }
        let count = matches.len();
        let pages = count.div_ceil(PAGE_ROWS);
        session.page = session.page.min(pages - 1);
        let rows = std::array::from_fn(|index| {
            let row = matches.get(session.page * PAGE_ROWS + index)?;
            Some(match (&session.mode, row.title()) {
                (Mode::Site { .. }, title) => title.unwrap_or("Untitled page").to_owned(),
                (_, Some(title)) => format!("{} · {title}", row.site()),
                (_, None) => row.site().to_owned(),
            })
        });
        let count_label = if query.trim().is_empty() {
            if count == 1 {
                "1 earlier page".to_owned()
            } else {
                format!("{count} earlier pages")
            }
        } else if count == 1 {
            "1 match".to_owned()
        } else {
            format!("{count} matches")
        };
        let status = if pages == 1 {
            count_label
        } else {
            format!("{count_label} · {}/{}", session.page + 1, pages)
        };
        Self {
            status,
            rows,
            groups: Default::default(),
            can_filter: true,
            can_previous: session.page > 0,
            can_next: session.page + 1 < pages,
        }
    }
}

impl HistoryPanel {
    pub(super) fn build(restore_menu_focus: impl Fn(&Window) + 'static) -> Option<Self> {
        if currently_on(ThreadId::UI) == 0 {
            return None;
        }
        let driver = Rc::new(Driver {
            controls: OnceCell::new(),
            session: RefCell::new(None),
            epoch: Cell::new(0),
            deferred_blur: Cell::new(None),
            resetting: Cell::new(false),
            restore_menu_focus: Box::new(restore_menu_focus),
        });
        let weak = Rc::downgrade(&driver);
        let mut resize = HistoryOrderLayout::new(weak.clone());
        let panel = panel_create(Some(&mut resize))?;
        panel.set_to_box_layout(Some(&history_layout(false, 2, 8)))?;
        panel.set_id(PANEL);
        panel.set_visible(0);
        let (header, header_layout) = container(true, 6, 0)?;
        let heading = button(&weak, Command::Display, 0, HISTORY_HEADING, 155)?;
        let done = button(&weak, Command::Done, DONE, "Done", 58)?;
        let group_mode = button(&weak, Command::GroupMode, GROUP_MODE, "By site", 78)?;
        add_flex(&header, &header_layout, View::from(&heading));
        header.add_child_view(Some(&mut View::from(&group_mode)));
        header.add_child_view(Some(&mut View::from(&done)));
        panel.add_child_view(Some(&mut View::from(&header)));

        let mut editor = HistoryFilter::new(weak.clone());
        let input = textfield_create(Some(&mut editor))?;
        input.set_id(FILTER);
        input.set_accessible_name(Some(&CefString::from("Filter this tab’s history")));
        input.set_placeholder_text(Some(&CefString::from("Filter titles or sites")));
        let (filter_row, filter_layout) = container(true, 6, 0)?;
        let clear_filter = button(
            &weak,
            Command::ClearFilter,
            CLEAR_FILTER,
            "Clear filter",
            84,
        )?;
        clear_filter.set_enabled(0);
        clear_filter.set_visible(0);
        add_flex(&filter_row, &filter_layout, View::from(&input));
        filter_row.add_child_view(Some(&mut View::from(&clear_filter)));
        let order = button(
            &weak,
            Command::ToggleOrder,
            ORDER,
            "Oldest first",
            ORDER_WIDTH,
        )?;
        order.set_enabled(0);
        order.set_visible(0);
        filter_row.add_child_view(Some(&mut View::from(&order)));
        panel.add_child_view(Some(&mut View::from(&filter_row)));

        let rows = [
            button(&weak, Command::Display, 0, "", 40)?,
            button(&weak, Command::Display, 0, "", 40)?,
            button(&weak, Command::Display, 0, "", 40)?,
        ];
        for row in &rows {
            row.set_visible(0);
            panel.add_child_view(Some(&mut View::from(row)));
        }

        let groups = [
            button(&weak, Command::GroupRow(0), GROUP_ROWS[0], "", 40)?,
            button(&weak, Command::GroupRow(1), GROUP_ROWS[1], "", 40)?,
            button(&weak, Command::GroupRow(2), GROUP_ROWS[2], "", 40)?,
        ];
        for group in &groups {
            group.set_horizontal_alignment(HorizontalAlignment::LEFT);
            group.set_visible(0);
            group.set_enabled(0);
            panel.add_child_view(Some(&mut View::from(group)));
        }

        let (pager, pager_layout) = container(true, 4, 0)?;
        let status = button(&weak, Command::Display, STATUS, "", 40)?;
        let previous = button(&weak, Command::Previous, PREVIOUS, "Prev", 54)?;
        let next = button(&weak, Command::Next, NEXT, "Next", 54)?;
        previous.set_accessible_name(Some(&CefString::from("Previous results")));
        next.set_accessible_name(Some(&CefString::from("Next results")));
        add_flex(&pager, &pager_layout, View::from(&status));
        pager.add_child_view(Some(&mut View::from(&previous)));
        pager.add_child_view(Some(&mut View::from(&next)));
        panel.add_child_view(Some(&mut View::from(&pager)));

        driver
            .controls
            .set(Controls {
                panel,
                heading,
                filter_row,
                input,
                clear_filter,
                order,
                done,
                previous,
                next,
                status,
                rows,
                group_mode,
                groups,
            })
            .ok()?;
        Some(Self { driver })
    }

    /// Attach lazily, once, immediately before the exact direct deck view.
    pub(super) fn attach_before(&self, window: &Window, deck: &View) -> bool {
        if !active_window(window) {
            return false;
        }
        let Some(ui) = self.driver.controls.get() else {
            return false;
        };
        if window.view_for_id(PANEL).is_some() || ui.panel.is_attached() != 0 {
            return false;
        }
        let Some(index) = (0..window.child_view_count())
            .filter_map(|index| i32::try_from(index).ok())
            .find(|&index| {
                window
                    .child_view_at(index)
                    .is_some_and(|child| same(&child, deck))
            })
        else {
            return false;
        };
        let mut view = View::from(&ui.panel);
        window.add_child_view_at(Some(&mut view), index);
        if registered(window, &ui.panel)
            && window
                .child_view_at(index)
                .is_some_and(|child| same(&child, &view))
        {
            true
        } else {
            if ui.panel.is_attached() != 0 {
                window.remove_child_view(Some(&mut view));
            }
            false
        }
    }

    pub(super) fn is_open(&self) -> bool {
        self.driver
            .session
            .try_borrow()
            .is_ok_and(|state| state.is_some())
    }

    /// Caller must have consumed a trusted, explicit native history-button
    /// intent already. This only paints that result; it cannot capture.
    pub(super) fn open(&self, window: &Window, snapshot: Option<Snapshot>) -> bool {
        if !active_window(window) || self.is_open() {
            return false;
        }
        let Some(ui) = self.driver.controls.get() else {
            return false;
        };
        if !registered(window, &ui.panel) {
            return false;
        }
        let Some(epoch) = self.driver.epoch.get().checked_add(1) else {
            return false;
        };
        self.driver.epoch.set(epoch);
        self.driver.deferred_blur.set(None);
        let Ok(mut state) = self.driver.session.try_borrow_mut() else {
            return false;
        };
        *state = Some(Session {
            snapshot,
            query: Some(String::new()),
            page: 0,
            mode: Mode::Chronological,
            order: RowOrder::default(),
        });
        drop(state);
        self.driver.scrub_input(ui);
        if !self.driver.refresh(ui) {
            self.driver.dismiss(false);
            return false;
        }
        ui.panel.set_visible(1);
        window.set_accelerator(CLOSE_HISTORY, KEY_ESCAPE, 0, 0, 0, 1);
        window.layout();
        let focus = if ui.input.is_enabled() != 0 {
            View::from(&ui.input)
        } else {
            View::from(&ui.done)
        };
        if !active_window(window) || focus.is_drawn() == 0 {
            self.driver.dismiss(false);
            return false;
        }
        focus.request_focus();
        if !self.is_open() || focus.has_focus() == 0 {
            self.driver.dismiss(false);
            return false;
        }
        true
    }

    /// Restore only after explicit Done/Escape, not navigation or focus loss.
    pub(super) fn dismiss(&self, restore_focus: bool) -> bool {
        self.driver.dismiss(restore_focus)
    }

    /// Window teardown drops model data even if Views are already unavailable.
    /// No Window calls or focus restoration are made here.
    pub(super) fn retire(&self) {
        self.driver.retire();
    }
}

fn history_layout(horizontal: bool, gap: i32, inset: i32) -> BoxLayoutSettings {
    BoxLayoutSettings {
        horizontal: i32::from(horizontal),
        between_child_spacing: gap,
        inside_border_insets: Insets {
            left: inset,
            right: inset,
            ..Insets::default()
        },
        cross_axis_alignment: AxisAlignment::STRETCH,
        ..BoxLayoutSettings::default()
    }
}

fn container(horizontal: bool, gap: i32, inset: i32) -> Option<(Panel, BoxLayout)> {
    let panel = panel_create(None)?;
    let layout = panel.set_to_box_layout(Some(&history_layout(horizontal, gap, inset)))?;
    Some((panel, layout))
}

fn order_fits(window: &Window) -> bool {
    window.client_area_bounds_in_screen().width >= ORDER_MIN_WIDTH
}

fn add_flex(panel: &Panel, layout: &BoxLayout, mut view: View) {
    panel.add_child_view(Some(&mut view));
    layout.set_flex_for_view(Some(&mut view), 1);
}

fn active_window(window: &Window) -> bool {
    currently_on(ThreadId::UI) != 0
        && window.is_valid() != 0
        && window.is_closed() == 0
        && window.is_active() != 0
}

fn same(left: &View, right: &View) -> bool {
    left.is_valid() != 0 && right.is_valid() != 0 && left.is_same(Some(&mut right.clone())) != 0
}

fn registered(window: &Window, panel: &Panel) -> bool {
    window.is_valid() != 0
        && panel.is_valid() != 0
        && panel.is_attached() != 0
        && window
            .view_for_id(PANEL)
            .is_some_and(|view| same(&view, &View::from(panel)))
        && panel
            .window()
            .is_some_and(|owner| same(&View::from(&owner), &View::from(window)))
}

fn set_label(label: &LabelButton, value: &str) {
    if label.is_valid() == 0 {
        return;
    }
    let text = CefString::from(value);
    label.set_text(Some(&text));
    label.set_accessible_name(Some(&text));
}

fn set_heading(label: &LabelButton, site: Option<&str>) {
    if label.is_valid() == 0 {
        return;
    }
    set_label(label, site.unwrap_or(HISTORY_HEADING));
    if let Some(site) = site {
        let context = CefString::from(format!("This tab’s history for {site}").as_str());
        label.set_accessible_name(Some(&context));
        label.set_tooltip_text(Some(&context));
    } else {
        label.set_tooltip_text(None);
    }
}

impl Driver {
    fn refresh(&self, ui: &Controls) -> bool {
        let order_fits = ui.panel.window().is_some_and(|window| order_fits(&window));
        let (projection, site_heading, mode_label, has_sites, can_clear_filter, order_action) = {
            let Ok(mut state) = self.session.try_borrow_mut() else {
                return false;
            };
            let Some(session) = state.as_mut() else {
                return false;
            };
            if !order_fits {
                session.restore_compact_order();
            }
            let has_sites = session
                .snapshot
                .as_ref()
                .and_then(|snapshot| snapshot.filter("").ok())
                .is_some_and(|rows| !rows.is_empty());
            (
                Projection::for_session(session),
                session.site_heading().map(str::to_owned),
                session.mode.label(),
                has_sites,
                session.can_clear_filter(),
                (order_fits && session.can_sort()).then_some(session.order.action_label()),
            )
        };
        set_heading(&ui.heading, site_heading.as_deref());
        set_label(&ui.group_mode, mode_label);
        ui.group_mode.set_visible(i32::from(has_sites));
        ui.group_mode.set_enabled(i32::from(has_sites));
        set_label(&ui.status, &projection.status);
        ui.filter_row.set_visible(i32::from(projection.can_filter));
        ui.input.set_visible(i32::from(projection.can_filter));
        ui.input.set_enabled(i32::from(projection.can_filter));
        let can_clear = i32::from(projection.can_filter && can_clear_filter);
        ui.clear_filter.set_enabled(can_clear);
        ui.clear_filter.set_visible(can_clear);
        let show_order = i32::from(order_action.is_some());
        if show_order == 0 && ui.order.has_focus() != 0 && projection.can_filter {
            // A resize can retire the focused control; restore the exact
            // panel editor before hiding it, never the page or address bar.
            ui.input.request_focus();
        }
        set_label(&ui.order, order_action.unwrap_or_default());
        ui.order.set_enabled(show_order);
        ui.order.set_visible(show_order);
        for (label, value) in ui.rows.iter().zip(projection.rows) {
            set_label(label, value.as_deref().unwrap_or_default());
            label.set_visible(i32::from(value.is_some()));
        }
        for (group, caption) in ui.groups.iter().zip(projection.groups) {
            set_label(group, caption.as_deref().unwrap_or_default());
            if let Some(caption) = caption {
                let accessible = format!("Show earlier pages: {caption}");
                group.set_accessible_name(Some(&CefString::from(accessible.as_str())));
                group.set_tooltip_text(Some(&CefString::from(accessible.as_str())));
                group.set_visible(1);
                group.set_enabled(1);
            } else {
                group.set_tooltip_text(None);
                group.set_enabled(0);
                group.set_visible(0);
            }
        }
        let has_multiple = projection.can_previous || projection.can_next;
        for (label, enabled) in [
            (&ui.previous, projection.can_previous),
            (&ui.next, projection.can_next),
        ] {
            label.set_enabled(i32::from(enabled));
            label.set_visible(i32::from(has_multiple));
        }
        if !self
            .session
            .try_borrow()
            .is_ok_and(|session| session.is_some())
        {
            self.scrub(ui);
            return false;
        }
        true
    }

    fn scrub_input(&self, ui: &Controls) {
        if ui.input.is_valid() != 0 {
            let was_resetting = self.resetting.replace(true);
            ui.input.set_text(Some(&CefString::from("")));
            ui.input.clear_edit_history();
            self.resetting.set(was_resetting);
        }
    }

    fn scrub(&self, ui: &Controls) {
        self.scrub_input(ui);
        set_heading(&ui.heading, None);
        set_label(&ui.status, "");
        set_label(&ui.order, "");
        ui.order.set_enabled(0);
        ui.order.set_visible(0);
        for label in ui.rows.iter().chain(&ui.groups) {
            set_label(label, "");
            label.set_tooltip_text(None);
        }
    }

    fn forget(&self) -> bool {
        self.deferred_blur.set(None);
        self.session.borrow_mut().take().is_some()
    }

    fn dismiss(&self, restore_focus: bool) -> bool {
        let had_session = self.forget();
        let Some(ui) = self.controls.get() else {
            return had_session;
        };
        if currently_on(ThreadId::UI) == 0 {
            return had_session;
        }
        let panel_valid = ui.panel.is_valid() != 0;
        if !had_session && (!panel_valid || ui.panel.is_visible() == 0) {
            return false;
        }
        self.scrub(ui);
        if !panel_valid {
            return had_session;
        }
        let window = ui.panel.window().filter(|window| {
            window.is_valid() != 0 && window.is_closed() == 0 && registered(window, &ui.panel)
        });
        if let Some(window) = &window {
            window.remove_accelerator(CLOSE_HISTORY);
        }
        ui.panel.set_visible(0);
        if let Some(window) = &window {
            window.layout();
            if restore_focus && active_window(window) {
                (self.restore_menu_focus)(window);
            }
        }
        true
    }

    fn retire(&self) {
        self.forget();
        if currently_on(ThreadId::UI) != 0
            && let Some(ui) = self.controls.get()
        {
            self.scrub(ui);
        }
    }

    fn live_controls(&self) -> Option<(&Controls, Window)> {
        if currently_on(ThreadId::UI) == 0
            || !self
                .session
                .try_borrow()
                .is_ok_and(|session| session.is_some())
        {
            return None;
        }
        let ui = self.controls.get()?;
        if ui.panel.is_valid() == 0 || ui.panel.is_visible() == 0 {
            return None;
        }
        let window = ui.panel.window()?;
        (active_window(&window) && registered(&window, &ui.panel)).then_some((ui, window))
    }

    fn edited(&self, field: &Textfield) {
        if self.resetting.get() {
            return;
        }
        let Some((ui, window)) = self.live_controls() else {
            return;
        };
        if !same(&View::from(field), &View::from(&ui.input)) || field.has_focus() == 0 {
            return;
        }
        let input = bounded_text(field);
        let update = {
            let Ok(mut state) = self.session.try_borrow_mut() else {
                return;
            };
            let Some(session) = state.as_mut() else {
                return;
            };
            let accepted = input.filter(|query| {
                session
                    .snapshot
                    .as_ref()
                    .is_some_and(|snapshot| snapshot.filter(query).is_ok())
            });
            session.edit_filter(accepted)
        };
        match update {
            FilterEdit::Unchanged => return,
            FilterEdit::Changed => {}
            FilterEdit::Rejected => self.scrub_input(ui),
        }
        if self.refresh(ui) {
            window.layout();
        } else {
            self.dismiss(false);
        }
    }

    fn pressed(&self, button: &Button, command: Command) {
        let Some((ui, window)) = self.live_controls() else {
            return;
        };
        let expected = match command {
            Command::Display => return,
            Command::Done => &ui.done,
            Command::ClearFilter => &ui.clear_filter,
            Command::ToggleOrder => &ui.order,
            Command::Previous => &ui.previous,
            Command::Next => &ui.next,
            Command::GroupMode => &ui.group_mode,
            Command::GroupRow(index) => match ui.groups.get(index) {
                Some(group) => group,
                None => return,
            },
        };
        if button.is_drawn() == 0
            || button.is_enabled() == 0
            || !same(&View::from(button), &View::from(expected))
        {
            return;
        }
        if command == Command::Done {
            self.dismiss(true);
            return;
        }
        if command == Command::ClearFilter {
            self.clear_filter(ui, &window);
            return;
        }
        if command == Command::ToggleOrder {
            if order_fits(&window)
                && self
                    .session
                    .try_borrow_mut()
                    .ok()
                    .and_then(|mut state| state.as_mut().map(Session::toggle_order))
                    == Some(true)
            {
                if self.refresh(ui) {
                    window.layout();
                } else {
                    self.dismiss(false);
                }
            }
            return;
        }
        if matches!(command, Command::GroupMode | Command::GroupRow(_)) {
            self.change_group(ui, &window, command);
            return;
        }
        if !self.step_page(ui, &window, command) {
            return;
        }
        if expected.is_enabled() == 0 {
            let other = if command == Command::Previous {
                &ui.next
            } else {
                &ui.previous
            };
            if other.is_enabled() != 0 {
                other.request_focus();
            } else {
                ui.input.request_focus();
            }
        }
    }

    fn clear_filter(&self, ui: &Controls, window: &Window) {
        if ui.input.is_drawn() == 0 || ui.input.is_enabled() == 0 {
            return;
        }
        let cleared = self
            .session
            .try_borrow_mut()
            .ok()
            .and_then(|mut state| state.as_mut().map(Session::clear_filter));
        if cleared != Some(true) {
            return;
        }
        // Restore focus before hiding the button under the native callback.
        ui.input.request_focus();
        self.scrub_input(ui);
        if self.refresh(ui) && ui.input.has_focus() != 0 {
            window.layout();
        } else {
            self.dismiss(false);
        }
    }

    fn change_group(&self, ui: &Controls, window: &Window, command: Command) {
        {
            let Ok(mut state) = self.session.try_borrow_mut() else {
                return;
            };
            let Some(session) = state.as_mut() else {
                return;
            };
            match command {
                Command::GroupRow(index) if session.choose_site(index) => {}
                Command::GroupMode => session.toggle_group_mode(),
                _ => return,
            }
        }
        if !self.refresh(ui) {
            self.dismiss(false);
            return;
        }
        window.layout();
        // A group row is now hidden. Never send its focus to the web page.
        if ui.group_mode.is_drawn() != 0 && ui.group_mode.is_enabled() != 0 {
            ui.group_mode.request_focus();
        }
    }

    fn page_from_filter(&self, field: &Textfield, command: Command) -> bool {
        let Some((ui, window)) = self.live_controls() else {
            return false;
        };
        if field.is_valid() == 0
            || field.is_drawn() == 0
            || field.is_enabled() == 0
            || field.has_focus() == 0
            || !same(&View::from(field), &View::from(&ui.input))
        {
            return false;
        }
        let pager = match command {
            Command::Previous => &ui.previous,
            Command::Next => &ui.next,
            _ => return false,
        };
        if pager.is_enabled() != 0 {
            self.step_page(ui, &window, command);
        }
        // An edge is a no-op, not a fallback to a different action.
        true
    }

    fn step_page(&self, ui: &Controls, window: &Window, command: Command) -> bool {
        {
            let Ok(mut state) = self.session.try_borrow_mut() else {
                return false;
            };
            let Some(session) = state.as_mut() else {
                return false;
            };
            session.page = match command {
                Command::Previous => session.page.saturating_sub(1),
                Command::Next => session.page.saturating_add(1),
                _ => return false,
            };
        }
        if !self.refresh(ui) {
            self.dismiss(false);
            return false;
        }
        window.layout();
        true
    }

    fn defer_blur(self: &Rc<Self>) {
        if currently_on(ThreadId::UI) == 0
            || !self
                .session
                .try_borrow()
                .is_ok_and(|session| session.is_some())
        {
            return;
        }
        let epoch = self.epoch.get();
        if self.deferred_blur.replace(Some(epoch)) == Some(epoch) {
            return;
        }
        let mut task = VerifyFocus::new(Rc::downgrade(self), epoch);
        if post_task(ThreadId::UI, Some(&mut task)) == 0 {
            self.dismiss(false);
        }
    }

    fn finish_blur(&self, epoch: u64) {
        if self.epoch.get() != epoch || self.deferred_blur.get() != Some(epoch) {
            return;
        }
        self.deferred_blur.set(None);
        let inside = self.live_controls().is_some_and(|(ui, _)| {
            ui.input.has_focus() != 0
                || ui.clear_filter.has_focus() != 0
                || (ui.order.has_focus() != 0 && ui.order.is_drawn() != 0)
                || ui.done.has_focus() != 0
                || ui.previous.has_focus() != 0
                || ui.next.has_focus() != 0
                || ui.group_mode.has_focus() != 0
                || ui.groups.iter().any(|group| group.has_focus() != 0)
        });
        if !inside {
            self.dismiss(false);
        }
    }
}

fn bounded_text(field: &Textfield) -> Option<String> {
    let raw = field.text();
    let data: Option<&sys::_cef_string_utf16_t> = (&raw).into();
    if data.is_some_and(|data| data.length > MAX_QUERY_BYTES) {
        return None;
    }
    let query = CefString::from(&raw).to_string();
    (query.len() <= MAX_QUERY_BYTES && !query.contains('\u{fffd}')).then_some(query)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Command {
    Display,
    Done,
    ClearFilter,
    ToggleOrder,
    Previous,
    Next,
    GroupMode,
    GroupRow(usize),
}

// Native Views sends a non-character KeyPressed as RAWKEYDOWN; do not
// accept a second phase, modified/system keys, keypad aliases or repeats.
fn filter_page_key(event: &KeyEvent) -> Option<Command> {
    const OTHER_FLAGS: u32 = EventFlags::CEF_EVENTFLAG_ALT_DOWN.0
        | EventFlags::CEF_EVENTFLAG_ALTGR_DOWN.0
        | EventFlags::CEF_EVENTFLAG_SHIFT_DOWN.0
        | EventFlags::CEF_EVENTFLAG_CONTROL_DOWN.0
        | EventFlags::CEF_EVENTFLAG_COMMAND_DOWN.0
        | EventFlags::CEF_EVENTFLAG_IS_REPEAT.0
        | EventFlags::CEF_EVENTFLAG_IS_KEY_PAD.0;
    if event.type_ != KeyEventType::RAWKEYDOWN
        || event.is_system_key != 0
        || event.modifiers & OTHER_FLAGS != 0
    {
        return None;
    }
    match event.windows_key_code {
        KEY_PAGE_UP => Some(Command::Previous),
        KEY_PAGE_DOWN => Some(Command::Next),
        _ => None,
    }
}

fn button(
    driver: &Weak<Driver>,
    command: Command,
    id: i32,
    title: &str,
    width: i32,
) -> Option<LabelButton> {
    let mut delegate = HistoryButton::new(driver.clone(), command, width);
    let title = CefString::from(title);
    let button = label_button_create(Some(&mut delegate), Some(&title))?;
    if id != 0 {
        button.set_id(id);
    }
    button.set_accessible_name(Some(&title));
    let interactive = command != Command::Display;
    button.set_focusable(i32::from(interactive));
    button.set_enabled(i32::from(interactive));
    if !interactive {
        button.set_horizontal_alignment(HorizontalAlignment::LEFT);
    }
    Some(button)
}

wrap_button_delegate! {
    struct HistoryButton {
        driver: Weak<Driver>,
        command: Command,
        width: i32,
    }

    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: self.width, height: 24 }
        }
        fn minimum_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: 0, height: 24 }
        }
        fn on_blur(&self, _view: Option<&mut View>) {
            if self.command != Command::Display
                && let Some(driver) = self.driver.upgrade()
            {
                driver.defer_blur();
            }
        }
    }

    impl ButtonDelegate {
        fn on_button_pressed(&self, button: Option<&mut Button>) {
            if self.command != Command::Display
                && let (Some(driver), Some(button)) = (self.driver.upgrade(), button)
            {
                driver.pressed(button, self.command);
            }
        }
    }
}

wrap_textfield_delegate! {
    struct HistoryFilter {
        driver: Weak<Driver>,
    }

    impl ViewDelegate {
        fn on_blur(&self, _view: Option<&mut View>) {
            if let Some(driver) = self.driver.upgrade() {
                driver.defer_blur();
            }
        }
    }

    impl TextfieldDelegate {
        fn on_after_user_action(&self, field: Option<&mut Textfield>) {
            if let (Some(driver), Some(field)) = (self.driver.upgrade(), field) {
                driver.edited(field);
            }
        }

        fn on_key_event(&self, field: Option<&mut Textfield>, event: Option<&KeyEvent>) -> i32 {
            let (Some(driver), Some(field), Some(event)) = (self.driver.upgrade(), field, event)
            else {
                return 0;
            };
            if field.has_focus() == 0
                || !matches!(event.type_, KeyEventType::RAWKEYDOWN | KeyEventType::KEYDOWN)
                || driver.live_controls().is_none()
            {
                return 0;
            }
            match event.windows_key_code {
                KEY_ESCAPE => i32::from(driver.dismiss(true)),
                KEY_ENTER => 1,
                _ => i32::from(
                    filter_page_key(event)
                        .is_some_and(|command| driver.page_from_filter(field, command)),
                ),
            }
        }
    }
}

wrap_panel_delegate! {
    struct HistoryOrderLayout {
        driver: Weak<Driver>,
    }

    impl ViewDelegate {
        fn on_layout_changed(&self, view: Option<&mut View>, _bounds: Option<&Rect>) {
            let (Some(driver), Some(view)) = (self.driver.upgrade(), view) else { return };
            let Some((ui, window)) = driver.live_controls() else { return };
            if !same(view, &View::from(&ui.panel)) {
                return;
            }
            let changes_fit = driver
                .session
                .try_borrow()
                .ok()
                .and_then(|state| {
                    let session = state.as_ref()?;
                    let fits = order_fits(&window);
                    Some(
                        (fits && session.can_sort()) != (ui.order.is_visible() != 0)
                            || (!fits && session.order == RowOrder::Oldest),
                    )
                })
                .unwrap_or(false);
            if changes_fit {
                // The native layout callback must not alter its own view tree.
                let mut task =
                    RefreshHistoryOrder::new(Rc::downgrade(&driver), driver.epoch.get());
                let _ = post_task(ThreadId::UI, Some(&mut task));
            }
        }
    }

    impl PanelDelegate {}
}

wrap_task! {
    struct RefreshHistoryOrder {
        driver: Weak<Driver>,
        epoch: u64,
    }

    impl Task {
        fn execute(&self) {
            let Some(driver) = self.driver.upgrade() else { return };
            if driver.epoch.get() != self.epoch {
                return;
            }
            let Some((ui, window)) = driver.live_controls() else { return };
            if driver.refresh(ui) {
                window.layout();
            } else {
                driver.dismiss(false);
            }
        }
    }
}

wrap_task! {
    struct VerifyFocus {
        driver: Weak<Driver>,
        epoch: u64,
    }

    impl Task {
        fn execute(&self) {
            if let Some(driver) = self.driver.upgrade() {
                driver.finish_blur(self.epoch);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use symul_library_model::tab_history::Scan;

    fn session(titles: &[&str]) -> Session {
        let mut scan = Scan::default();
        let count = titles.len();
        for (index, title) in titles.iter().enumerate() {
            scan.observe(index, count + 1, false, Visit::new("local.test", title))
                .unwrap();
        }
        scan.observe(count, count + 1, true, None).unwrap();
        Session {
            snapshot: Some(scan.finish().unwrap()),
            query: Some(String::new()),
            page: 0,
            mode: Mode::Chronological,
            order: RowOrder::default(),
        }
    }

    #[test]
    fn reversing_visible_chronology_preserves_filter_and_restarts_paging() {
        let mut state = session(&[
            "Trail One",
            "Other",
            "Trail Three",
            "Trail Four",
            "Trail Five",
        ]);
        assert_eq!(state.edit_filter(Some("Trail".into())), FilterEdit::Changed);
        state.page = 1;
        assert!(state.toggle_order());
        let oldest = Projection::for_session(&mut state);
        assert_eq!(oldest.status, "4 matches · 1/2");
        assert_eq!(oldest.rows[0].as_deref(), Some("local.test · Trail One"));
        assert_eq!(oldest.rows[2].as_deref(), Some("local.test · Trail Four"));
        state.page = 1;
        let page_two = Projection::for_session(&mut state);
        assert_eq!(page_two.rows[0].as_deref(), Some("local.test · Trail Five"));
        state.toggle_group_mode();
        assert!(!state.toggle_order());
        assert_eq!(
            Projection::for_session(&mut state).groups[0].as_deref(),
            Some("local.test · 4 pages")
        );
        state.toggle_group_mode();
        assert_eq!(
            Projection::for_session(&mut state).rows[0].as_deref(),
            Some("local.test · Trail One")
        );
        state.restore_compact_order();
        assert_eq!(state.query.as_deref(), Some("Trail"));
        assert_eq!(
            Projection::for_session(&mut state).rows[0].as_deref(),
            Some("local.test · Trail Five")
        );
        assert_eq!(state.edit_filter(Some("Other".into())), FilterEdit::Changed);
        assert!(!state.toggle_order());
    }

    #[test]
    fn displays_at_most_three_and_labels_exact_total_without_reordering() {
        let mut state = session(&["One", "Two", "Three", "Four"]);
        let first = Projection::for_session(&mut state);
        assert_eq!(first.status, "4 earlier pages · 1/2");
        assert_eq!(first.rows[0].as_deref(), Some("local.test · Four"));
        assert_eq!(first.rows[2].as_deref(), Some("local.test · Two"));
        assert!(first.can_next && !first.can_previous);
        state.page = 7;
        let last = Projection::for_session(&mut state);
        assert_eq!(last.status, "4 earlier pages · 2/2");
        assert_eq!(last.rows[0].as_deref(), Some("local.test · One"));
        assert!(last.rows[1..].iter().all(Option::is_none));
        assert!(last.can_previous && !last.can_next);
    }

    #[test]
    fn group_order_counts_and_selected_site_use_only_filtered_snapshot_rows() {
        let mut scan = Scan::default();
        for (index, (host, title)) in [
            ("a.test", "Alpha"),
            ("b.test", "Beta"),
            ("a.test", "Another"),
            ("b.test", "Better"),
            ("b.test", "Both"),
        ]
        .into_iter()
        .enumerate()
        {
            scan.observe(index, 6, false, Visit::new(host, title))
                .unwrap();
        }
        scan.observe(5, 6, true, None).unwrap();
        let mut state = Session {
            snapshot: Some(scan.finish().unwrap()),
            query: Some(String::new()),
            page: 0,
            mode: Mode::Sites,
            order: RowOrder::default(),
        };
        let grouped = Projection::for_session(&mut state);
        assert_eq!(grouped.status, "Sites found: 2");
        assert_eq!(grouped.groups[0].as_deref(), Some("b.test · 3 pages"));
        assert_eq!(grouped.groups[1].as_deref(), Some("a.test · 2 pages"));
        assert!(grouped.rows.iter().all(Option::is_none));
        state.query = Some("beta".to_owned());
        let filtered = Projection::for_session(&mut state);
        assert_eq!(filtered.status, "Sites found: 1");
        assert_eq!(filtered.groups[0].as_deref(), Some("b.test · 1 page"));
        assert!(filtered.groups[1].is_none());

        assert!(state.choose_site(0));
        let selected = Projection::for_session(&mut state);
        assert_eq!(selected.status, "1 match");
        assert_eq!(state.site_heading(), Some("b.test"));
        assert_eq!(selected.rows[0].as_deref(), Some("Beta"));
        state.query = Some("Alpha".to_owned());
        let excluded = Projection::for_session(&mut state);
        assert_eq!(excluded.status, "0 matches");
        assert_eq!(state.site_heading(), Some("b.test"));
        assert!(excluded.can_filter && excluded.rows.iter().all(Option::is_none));

        state.toggle_group_mode();
        state.toggle_group_mode();
        let restored = Projection::for_session(&mut state);
        assert_eq!(state.site_heading(), None);
        assert_eq!(restored.rows[0].as_deref(), Some("a.test · Alpha"));
    }

    #[test]
    fn returning_to_all_sites_restores_the_page_until_the_filter_changes() {
        let mut scan = Scan::default();
        let hosts = ["a.test", "b.test", "c.test", "d.test"];
        for (index, host) in hosts.into_iter().enumerate() {
            scan.observe(index, 5, false, Visit::new(host, "Earlier"))
                .unwrap();
        }
        scan.observe(4, 5, true, None).unwrap();
        let mut state = Session {
            snapshot: Some(scan.finish().unwrap()),
            query: Some(String::new()),
            page: 1,
            mode: Mode::Sites,
            order: RowOrder::default(),
        };
        assert!(!state.choose_site(1));
        assert!(state.choose_site(0));
        assert_eq!(state.site_heading(), Some("a.test"));
        assert_eq!(state.page, 0);
        let unchanged = state.edit_filter(Some(String::new()));
        assert_eq!(unchanged, FilterEdit::Unchanged);
        state.toggle_group_mode();
        let restored = Projection::for_session(&mut state);
        assert_eq!(restored.status, "Sites found: 4 · 2/2");

        assert!(state.choose_site(0));
        let edited = state.edit_filter(Some("earlier".to_owned()));
        assert_eq!(edited, FilterEdit::Changed);
        assert!(state.clear_filter());
        state.toggle_group_mode();
        let reset = Projection::for_session(&mut state);
        assert_eq!(reset.status, "Sites found: 4 · 1/2");

        state.page = 1;
        assert!(state.choose_site(0));
        assert_eq!(state.edit_filter(None), FilterEdit::Rejected);
        assert!(state.clear_filter());
        state.toggle_group_mode();
        assert_eq!(state.page, 0);
    }

    #[test]
    fn pager_key_accepts_only_unmodified_physical_nonrepeating_page_keys() {
        let mut event = KeyEvent {
            type_: KeyEventType::RAWKEYDOWN,
            windows_key_code: KEY_PAGE_DOWN,
            ..KeyEvent::default()
        };
        assert!(filter_page_key(&event) == Some(Command::Next));
        event.windows_key_code = KEY_PAGE_UP;
        assert!(filter_page_key(&event) == Some(Command::Previous));

        for flag in [
            EventFlags::CEF_EVENTFLAG_SHIFT_DOWN,
            EventFlags::CEF_EVENTFLAG_CONTROL_DOWN,
            EventFlags::CEF_EVENTFLAG_ALT_DOWN,
            EventFlags::CEF_EVENTFLAG_ALTGR_DOWN,
            EventFlags::CEF_EVENTFLAG_COMMAND_DOWN,
            EventFlags::CEF_EVENTFLAG_IS_KEY_PAD,
            EventFlags::CEF_EVENTFLAG_IS_REPEAT,
        ] {
            event.modifiers = flag.0;
            assert!(filter_page_key(&event).is_none());
        }
        event.modifiers = 0;
        event.is_system_key = 1;
        assert!(filter_page_key(&event).is_none());
        event.is_system_key = 0;
        for phase in [
            KeyEventType::KEYDOWN,
            KeyEventType::KEYUP,
            KeyEventType::CHAR,
        ] {
            event.type_ = phase;
            assert!(filter_page_key(&event).is_none());
        }
        event.type_ = KeyEventType::RAWKEYDOWN;
        event.windows_key_code = KEY_ENTER;
        assert!(filter_page_key(&event).is_none());
    }

    #[test]
    fn identical_filter_preserves_page_but_a_real_edit_or_rejection_resets_it() {
        let mut state = session(&["Trail One", "Trail Two", "Trail Three", "Trail Four"]);
        assert_eq!(state.edit_filter(Some("Trail".into())), FilterEdit::Changed);
        state.page = 1;
        assert_eq!(
            state.edit_filter(Some("Trail".into())),
            FilterEdit::Unchanged
        );
        assert_eq!(state.page, 1);
        let still_second = Projection::for_session(&mut state);
        assert_eq!(still_second.status, "4 matches · 2/2");
        assert_eq!(
            still_second.rows[0].as_deref(),
            Some("local.test · Trail One")
        );

        // The matcher trims whitespace, but the editor really changed text:
        // all four matches remain, and the next search starts on page one.
        assert_eq!(
            state.edit_filter(Some("Trail ".into())),
            FilterEdit::Changed
        );
        assert_eq!(state.page, 0);
        let first = Projection::for_session(&mut state);
        assert_eq!(first.status, "4 matches · 1/2");
        state.page = 1;
        assert_eq!(state.edit_filter(None), FilterEdit::Rejected);
        assert_eq!(state.page, 0);
        assert_eq!(state.edit_filter(None), FilterEdit::Rejected);
    }

    #[test]
    fn clear_filter_returns_to_first_page_without_changing_site_scope_or_snapshot() {
        let mut state = session(&["Trail One", "Trail Two", "Trail Three", "Trail Four"]);
        state.query = Some("Trail".to_owned());
        state.mode = Mode::Site {
            host: "local.test".to_owned(),
            return_page: 1,
        };
        state.page = 1;
        assert!(Projection::for_session(&mut state).can_previous);
        assert!(state.clear_filter());
        let Mode::Site { host, return_page } = &state.mode else {
            panic!("clearing the filter changed the site scope");
        };
        assert_eq!(host, "local.test");
        assert_eq!(*return_page, 0);
        let first = Projection::for_session(&mut state);
        assert_eq!(first.status, "4 earlier pages · 1/2");
        assert_eq!(state.site_heading(), Some("local.test"));
        assert_eq!(first.rows[0].as_deref(), Some("Trail Four"));
        assert!(!first.can_previous);
        assert!(!state.clear_filter());

        state.query = None;
        assert!(state.clear_filter()); // Recover from an editor admission failure.
        state.snapshot = None;
        state.query = Some("Trail".to_owned());
        assert!(!state.clear_filter());
    }

    #[test]
    fn site_heading_and_untitled_fallback_do_not_disclose_rejected_title() {
        let mut state = session(&["A /private?secret=data"]);
        state.mode = Mode::Site {
            host: "local.test".to_owned(),
            return_page: 0,
        };
        let scoped = Projection::for_session(&mut state);
        assert_eq!(state.site_heading(), Some("local.test"));
        assert_eq!(scoped.rows[0].as_deref(), Some("Untitled page"));
        state.query = None;
        assert_eq!(
            Projection::for_session(&mut state).status,
            "Filter not accepted"
        );
        assert_eq!(state.site_heading(), Some("local.test"));
        state.snapshot = None;
        assert_eq!(state.site_heading(), None);
    }

    #[test]
    fn distinguishes_unavailable_empty_and_literal_filter_results() {
        let mut state = session(&[]);
        let empty = Projection::for_session(&mut state);
        assert_eq!(empty.status, "No earlier pages to show");
        assert!(!empty.can_filter);

        // A complete scan can have an earlier entry that cannot be shown.
        // The empty state conveys nothing about whether such an entry exists.
        let mut omitted = Scan::default();
        omitted.observe(0, 2, false, None).unwrap();
        omitted.observe(1, 2, true, None).unwrap();
        state.snapshot = Some(omitted.finish().unwrap());
        let omitted = Projection::for_session(&mut state);
        assert_eq!(omitted.status, empty.status);
        assert!(!omitted.can_filter && !omitted.can_previous && !omitted.can_next);
        assert!(
            omitted
                .rows
                .iter()
                .chain(&omitted.groups)
                .all(Option::is_none)
        );

        state.snapshot = None;
        let blocked = Projection::for_session(&mut state);
        assert_eq!(blocked.status, "History unavailable for this page");
        assert!(!blocked.can_filter);
        state = session(&["Alpha", "A /private?secret=data", "Beta"]);
        state.query = Some("secret".to_owned());
        let redacted = Projection::for_session(&mut state);
        assert_eq!(redacted.status, "0 matches");
        assert!(redacted.can_filter && redacted.rows.iter().all(Option::is_none));
        state.query = Some("BEta".to_owned());
        let filtered = Projection::for_session(&mut state);
        assert_eq!(filtered.status, "1 match");
        assert_eq!(filtered.rows[0].as_deref(), Some("local.test · Beta"));
    }
}
