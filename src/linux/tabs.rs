//! Live Linux tab views driven by the renderer-independent Chrome model.

use std::{
    cell::{Cell, OnceCell, RefCell},
    collections::{HashMap, HashSet},
    rc::{Rc, Weak},
};

use cef::*;
use symul_chrome::{
    ActivePinPlan, BlankTabPlacement, Chrome, FocusRequest, SwitcherKey, Tab, TabId, TabMove,
    address_suggestions::OpenTab,
};
use symul_portable::calculator::Calculation;

use super::{
    APP_NAME, PageClient, PageViewStyle,
    address_suggestions::{Key as SuggestionKey, Outcome as SuggestionOutcome, SuggestionList},
    app_menu::{self, Action as MenuAction, AppMenu, TabOrderTarget, TabPlacementTarget},
    appearance::ChromeAppearance,
    blocked_attachment::{self, BlockedAttachment},
    bookmark_startup::BookmarkPreview,
    built_in_extensions::{self, BuiltInExtensions, ViewportSize},
    closed_pages::{ClosedPages, Owner as CloseOwner, ReopenEntry},
    concept_titlebar::{self, Titlebar},
    content_deck,
    downloads_panel::{self, DownloadsPanel},
    find_bar::{self, FindBar},
    focus_owner::CycleFocus,
    focus_timer::{self, FocusPanel},
    history_panel::{self, HistoryPanel},
    link_menu::LinkMenu,
    link_shelf::{
        self, LinkShelf,
        bulk_review::{Candidate, WindowKey},
    },
    navigation::{self, ToolbarAction, ToolbarActionBinding, ToolbarActionRoute},
    page_status::{self, PageStatus},
    site_receipt::{Event as SiteEvent, HostUpdate, PageIdentity, Receipt as SiteReceipt},
    tab_audio::{self, AudioKey},
    tab_history::{Intent as HistoryIntent, VerifiedOwner},
    tab_switcher::{self, Picker},
    vertical_tab_rail::Rail,
    window_lifetime::{BrowserTicket, WindowId},
    window_lifetime_host::{self, WindowOwner},
};
#[cfg(target_os = "linux")]
use super::{
    bookmark_create_intent::{Capture as BookmarkCapture, Source as BookmarkSource},
    bookmark_create_worker::SaveStatus,
    bookmark_save_panel::{Action as BookmarkCreateAction, SiteCapture as BookmarkSiteCapture},
};

const MAX_TABS: usize = 6;
const STRIP_PADDING: i32 = 8;
const STRIP_GAP: i32 = 6;
const CHIP_WIDTH: i32 = 106;
// Picker::attach and AppMenu::attach install these two children first.
const FIXED_STRIP_CONTROLS: usize = 2;
// Chrome::view reserves 152 px for the summary and uses 112 px per
// projected chip. Translate the measured native width into that system.
const MODEL_SUMMARY_WIDTH: u32 = 152;
const NATIVE_SUMMARY_WIDTH: u32 =
    (tab_switcher::SUMMARY_WIDTH + app_menu::MENU_WIDTH + STRIP_GAP + 2 * STRIP_PADDING) as u32;

fn strip_model_width(client_width: u32) -> u32 {
    client_width.saturating_sub(NATIVE_SUMMARY_WIDTH - MODEL_SUMMARY_WIDTH)
}

fn client_width(window: &Window) -> u32 {
    let width = window.client_area_bounds_in_screen().width;
    u32::try_from(if width > 0 {
        width
    } else {
        window.size().width
    })
    .unwrap_or(0)
}

/// A page-only request must still come from this tab and active document
/// generation when the queued native window action executes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct PageWindowSource {
    tab: TabId,
    generation: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct OpenPageTarget {
    tab: TabId,
    browser_id: i32,
    ticket: BrowserTicket,
    document: u64,
    generation: u64,
}

/// A transient native view, never stored as a browsing record.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct PageInfo {
    tab: TabId,
    browser: i32,
    ticket: BrowserTicket,
    document: u64,
    generation: u64,
    pub(super) identity: PageIdentity,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct SearchAudioStamp {
    tab: TabId,
    ticket: BrowserTicket,
    browser_id: i32,
    document: u64,
    muted: bool,
}

struct SearchAudioPage {
    stamp: SearchAudioStamp,
    receipt: SiteReceipt,
    browser: Browser,
    host: BrowserHost,
}

/// One proposed gesture for the actual current tab in a fresh live picker.
pub(super) struct PinPickerTarget {
    context: tab_switcher::WorkContext,
    size: (i32, i32),
    plan: ActivePinPlan,
    pub(super) pin: bool,
}

impl PinPickerTarget {
    pub(super) fn same_client_size(&self, window: &Window) -> bool {
        let size = window.client_area_bounds_in_screen();
        (size.width, size.height) == self.size
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct RailCloseReceipt {
    browser_id: i32,
    rail_epoch: u64,
    document_generation: u64,
}

#[derive(Default)]
struct PageWindowCloseQueue {
    serial: Cell<u64>,
    pending: Cell<Option<u64>>,
}

impl PageWindowCloseQueue {
    fn reserve(&self) -> Option<u64> {
        if self.pending.get().is_some() {
            return None;
        }
        let ticket = self.serial.get().checked_add(1)?;
        self.serial.set(ticket);
        self.pending.set(Some(ticket));
        Some(ticket)
    }

    fn take(&self, ticket: u64) -> bool {
        if self.pending.get() != Some(ticket) {
            return false;
        }
        self.cancel();
        true
    }

    fn cancel(&self) {
        self.pending.set(None);
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Cycle {
    Forward,
    Backward,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum TabSelection {
    Ordinal(usize),
    Last,
    Relative(Cycle),
}

fn select_from_order(
    tabs: &[Tab],
    source: Option<TabId>,
    selection: TabSelection,
) -> Option<TabId> {
    match selection {
        TabSelection::Ordinal(index) => tabs.get(index),
        TabSelection::Last => tabs.last(),
        TabSelection::Relative(direction) => {
            if tabs.len() < 2 {
                return None;
            }
            let active = tabs.iter().position(|tab| Some(tab.id()) == source)?;
            let offset = match direction {
                Cycle::Forward => 1,
                Cycle::Backward => tabs.len() - 1,
            };
            tabs.get((active + offset) % tabs.len())
        }
    }
    .map(Tab::id)
}

fn adjacent_tab(model: &Chrome, direction: Cycle) -> Option<TabId> {
    // The full logical order is independent of the currently fitted chips.
    let strip = model.view(u32::MAX);
    select_from_order(
        strip.visible_tabs,
        strip.active,
        TabSelection::Relative(direction),
    )
}
fn chip_at(strip: &Panel, index: i32, chip: &mut View) -> bool {
    chip.parent_view()
        .is_some_and(|mut parent| strip.is_same(Some(&mut parent)) != 0)
        && strip
            .child_view_at(index)
            .is_some_and(|child| child.is_same(Some(chip)) != 0)
}

fn reopen_address(browser: &Browser) -> Option<String> {
    if browser.is_valid() == 0 || browser.is_loading() != 0 {
        return None;
    }
    let entry = browser.host()?.visible_navigation_entry()?;
    if entry.is_valid() == 0 || entry.has_post_data() != 0 {
        return None;
    }
    let status = entry.http_status_code();
    if !(200..300).contains(&status) || matches!(status, 204 | 205) {
        return None;
    }
    let frame = browser.main_frame()?;
    if frame.is_valid() == 0 || frame.is_main() == 0 {
        return None;
    }
    let url = CefString::from(&frame.url()).to_string();
    let entry_url = CefString::from(&entry.url()).to_string();
    (url == entry_url).then_some(url)
}

const TAB_STRIP: i32 = 110;
const CONTENT_DECK: i32 = 111;
const CONTENT_BODY: i32 = 926;
const NEW_TAB: i32 = 112;
const CYCLE_TAB: i32 = 113;
const CLOSE_TAB: i32 = 114;
const CYCLE_PREVIOUS: i32 = 119;
const REOPEN_CLOSED_PAGE: i32 = 153;

/// A live tab's id, title and displayed address for local suggestions.
type AddressCandidate = (TabId, String, String);

#[derive(Clone, Copy, PartialEq, Eq)]
enum TabClose {
    Requested,
    Ready,
}

struct LiveView {
    id: TabId,
    view: BrowserView,
    button: LabelButton,
    site_receipt: SiteReceipt,
    ticket: Option<BrowserTicket>,
}

struct ToolbarServices {
    bookmark: ToolbarActionBinding,
    extensions_action: ToolbarActionBinding,
    downloads_action: ToolbarActionBinding,
    extensions: BuiltInExtensions,
    downloads: DownloadsPanel,
    refreshing: Cell<bool>,
}

impl ToolbarServices {
    fn action(&self, action: ToolbarAction) -> &ToolbarActionBinding {
        match action {
            ToolbarAction::Bookmark => &self.bookmark,
            ToolbarAction::Extensions => &self.extensions_action,
            ToolbarAction::Downloads => &self.downloads_action,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct ToolbarReceipt {
    tab: TabId,
    ticket: BrowserTicket,
    browser: i32,
}

#[derive(Default)]
pub(super) struct Tabs {
    window_owner: OnceCell<Rc<WindowOwner>>,
    appearance: Cell<ChromeAppearance>,
    blank_tab_placement: Cell<BlankTabPlacement>,
    model: RefCell<Chrome>,
    picker: RefCell<Option<Picker>>,
    concept_titlebar: RefCell<Option<Titlebar>>,
    vertical_rail: RefCell<Option<Rc<Rail>>>,
    rail_close_pending: Cell<bool>,
    rail_new_tab_pending: Cell<bool>,
    concept_painted: Cell<bool>,
    address_suggestions: RefCell<Option<Rc<SuggestionList>>>,
    app_menu: RefCell<Option<AppMenu>>,
    toolbar_services: RefCell<Option<Rc<ToolbarServices>>>,
    focus_timer: RefCell<Option<Rc<FocusPanel>>>,
    shelf: RefCell<Option<Rc<LinkShelf>>>,
    history: RefCell<Option<HistoryPanel>>,
    link_menu: LinkMenu,
    link_generation: Cell<u64>,
    find_bar: RefCell<Option<FindBar>>,
    views: RefCell<Vec<LiveView>>,
    browsers: RefCell<HashSet<TabId>>,
    tab_closes: RefCell<HashMap<TabId, TabClose>>,
    window_close_from_page: PageWindowCloseQueue,
    open_page_pending: Cell<bool>,
    closed_pages: RefCell<ClosedPages>,
    status_tab: Cell<Option<TabId>>,
    page_status: RefCell<PageStatus>,
    blocked_attachment: BlockedAttachment,
    strip_width: Cell<u32>,
    destroyed: Cell<bool>,
}

impl Tabs {
    pub(super) fn bind_window_owner(&self, owner: Rc<WindowOwner>) {
        if self.window_owner.set(owner).is_err() {
            window_lifetime_host::inconsistent("a tab owner was bound twice");
        }
    }

    pub(super) fn install(self: &Rc<Self>, window: &Window, initial_address: &str) -> Option<()> {
        let menu = AppMenu::build(Rc::downgrade(self), self.appearance.get())?;
        let navigation = navigation::toolbar(window, Rc::downgrade(self), menu.concept_trigger())?;
        let suggestions = SuggestionList::build(Rc::downgrade(self), self.appearance.get())?;
        let strip = panel_create(None)?;
        strip.set_id(TAB_STRIP);
        strip.set_to_box_layout(Some(&BoxLayoutSettings {
            horizontal: 1,
            between_child_spacing: STRIP_GAP,
            inside_border_insets: Insets {
                top: 3,
                left: STRIP_PADDING,
                bottom: 3,
                right: STRIP_PADDING,
            },
            cross_axis_alignment: AxisAlignment::STRETCH,
            ..BoxLayoutSettings::default()
        }))?;
        let picker = Picker::build(Rc::downgrade(self), MAX_TABS)?;
        let titlebar = picker.concept_titlebar()?;
        let rail = Rail::build(Rc::downgrade(self))?;
        let owner = Rc::downgrade(self);
        let capture = Rc::downgrade(self);
        let capture_page = Rc::downgrade(self);
        let capture_bulk = Rc::downgrade(self);
        let restore = Rc::downgrade(self);
        let window_key = WindowKey::new();
        let bulk_key = window_key.clone();
        let shelf = Rc::new(LinkShelf::build(
            self.appearance.get(),
            move |window, address| {
                owner
                    .upgrade()
                    .is_some_and(|tabs| tabs.can_open_tab() && tabs.open(window, address).is_some())
            },
            move |window| capture.upgrade()?.capture_session_site(window),
            move |window| capture_page.upgrade()?.capture_session_page(window),
            window_key,
            move |window| {
                capture_bulk
                    .upgrade()?
                    .bulk_session_candidates(window, &bulk_key)
            },
            move |_| {
                if let Some(menu) = restore.upgrade().and_then(|tabs| tabs.menu()) {
                    menu.focus_trigger();
                }
            },
        )?);
        let find_bar = FindBar::build(Rc::downgrade(self))?;
        let deck = content_deck::build(CONTENT_DECK)?;

        let column = window.set_to_box_layout(Some(&BoxLayoutSettings {
            horizontal: 0,
            cross_axis_alignment: AxisAlignment::STRETCH,
            ..BoxLayoutSettings::default()
        }))?;
        titlebar.attach(window);
        *self.concept_titlebar.borrow_mut() = Some(titlebar);
        *self.vertical_rail.borrow_mut() = Some(Rc::clone(&rail));
        window.add_child_view(Some(&mut View::from(&navigation)));
        suggestions.attach(window);
        *self.address_suggestions.borrow_mut() = Some(suggestions);
        window.add_child_view(Some(&mut View::from(&strip)));
        picker.attach(window, &strip);
        *self.picker.borrow_mut() = Some(picker);
        menu.attach(window, &strip);
        *self.app_menu.borrow_mut() = Some(menu);
        shelf.attach(window);
        *self.shelf.borrow_mut() = Some(shelf);
        find_bar.attach(window);
        *self.find_bar.borrow_mut() = Some(find_bar);
        page_status::attach(window)?;
        blocked_attachment::attach(window)?;
        let body = panel_create(None)?;
        body.set_id(CONTENT_BODY);
        let body_layout = body.set_to_box_layout(Some(&BoxLayoutSettings {
            horizontal: 1,
            cross_axis_alignment: AxisAlignment::STRETCH,
            ..BoxLayoutSettings::default()
        }))?;
        rail.attach(&body);
        let mut deck_view = View::from(&deck);
        body.add_child_view(Some(&mut deck_view));
        body_layout.set_flex_for_view(Some(&mut deck_view), 1);
        let mut body_view = View::from(&body);
        window.add_child_view(Some(&mut body_view));
        column.set_flex_for_view(Some(&mut body_view), 1);
        if let Some(owner) = self.window_owner.get().filter(|owner| owner.is_normal()) {
            self.install_toolbar_services(window, &body_view, owner)?;
        }
        window.set_accelerator(NEW_TAB, 84, 0, 1, 0, 1);
        window.set_accelerator(CYCLE_TAB, 9, 0, 1, 0, 1);
        window.set_accelerator(CYCLE_PREVIOUS, 9, 1, 1, 0, 1);
        window.set_accelerator(CLOSE_TAB, 87, 0, 1, 0, 1);
        window.set_accelerator(REOPEN_CLOSED_PAGE, 84, 1, 1, 0, 1);

        self.open(window, initial_address)
    }

    fn install_toolbar_services(
        self: &Rc<Self>,
        window: &Window,
        body: &View,
        owner: &Rc<WindowOwner>,
    ) -> Option<()> {
        let install = |kind, name, ready, activate| {
            navigation::install_toolbar_action(
                window,
                Rc::downgrade(self),
                kind,
                ToolbarActionRoute {
                    name,
                    ready,
                    activate,
                },
            )
        };
        let bookmark = install(
            ToolbarAction::Bookmark,
            "Bookmarks",
            Self::bookmark_toolbar_ready,
            Self::open_bookmark_from_toolbar,
        )?;
        let extensions_action = install(
            ToolbarAction::Extensions,
            "Extensions",
            Self::toolbar_ready,
            Self::open_extensions_from_toolbar,
        )?;
        let downloads_action = install(
            ToolbarAction::Downloads,
            "Downloads",
            Self::toolbar_ready,
            Self::open_downloads_from_toolbar,
        )?;
        let measure = Rc::downgrade(self);
        let extensions_focus = Rc::downgrade(self);
        let downloads_focus = Rc::downgrade(self);
        let extensions = BuiltInExtensions::build(
            Rc::downgrade(owner),
            move |window| measure.upgrade()?.toolbar_viewport(window),
            move |window| {
                if let Some(tabs) = extensions_focus.upgrade() {
                    tabs.restore_toolbar_action(window, ToolbarAction::Extensions);
                }
            },
            self.appearance.get(),
        )?;
        let downloads = DownloadsPanel::build(self.appearance.get().concept(), move |window| {
            if let Some(tabs) = downloads_focus.upgrade() {
                tabs.restore_toolbar_action(window, ToolbarAction::Downloads);
            }
        })?;
        if !extensions.attach_before(window, body) || !downloads.attach_before(window, body) {
            return None;
        }
        *self.toolbar_services.try_borrow_mut().ok()? = Some(Rc::new(ToolbarServices {
            bookmark,
            extensions_action,
            downloads_action,
            extensions,
            downloads,
            refreshing: Cell::new(false),
        }));
        Some(())
    }

    fn toolbar_services(&self) -> Option<Rc<ToolbarServices>> {
        self.toolbar_services.try_borrow().ok()?.clone()
    }

    // The already registered Window, current native BrowserView and the
    // lifetime ticket must all agree. No address, page script or scale hint
    // can become a toolbar or viewport receipt.
    fn toolbar_live(&self, window: &Window) -> Option<(ToolbarReceipt, BrowserView)> {
        let (owner, browser) = self.normal_window_request_source(window)?;
        if !owner.is_normal() || !owner.owns(window) {
            return None;
        }
        let tab = self.model.try_borrow().ok()?.view(u32::MAX).active?;
        let (view, ticket) = {
            let views = self.views.try_borrow().ok()?;
            let live = views.iter().find(|live| live.id == tab)?;
            (live.view.clone(), live.ticket?)
        };
        let mut active = window.view_for_id(navigation::ACTIVE_VIEW_ID)?;
        if view.is_same(Some(&mut active)) == 0
            || view.browser()?.identifier() != browser
            || !owner.has_browser(ticket, browser)
        {
            return None;
        }
        Some((
            ToolbarReceipt {
                tab,
                ticket,
                browser,
            },
            view,
        ))
    }

    fn toolbar_ready(&self, window: &Window) -> bool {
        self.toolbar_services().is_some() && self.toolbar_live(window).is_some()
    }

    fn toolbar_viewport(&self, window: &Window) -> Option<ViewportSize> {
        let (_, view) = self.toolbar_live(window)?;
        let bounds = view.bounds();
        ViewportSize::from_native(bounds.width, bounds.height)
    }

    pub(super) fn toolbar_content_layout(&self, view: &View) {
        if view.is_valid() == 0 || view.id() != navigation::ACTIVE_VIEW_ID {
            return;
        }
        if let Some(window) = view.window()
            && window
                .view_for_id(navigation::ACTIVE_VIEW_ID)
                .is_some_and(|mut actual| view.is_same(Some(&mut actual)) != 0)
        {
            self.refresh_toolbar_viewport(&window);
        }
    }

    fn refresh_toolbar_viewport(&self, window: &Window) {
        if let Some(services) = self.toolbar_services()
            && !services.refreshing.replace(true)
        {
            services.extensions.refresh(window);
            services.refreshing.set(false);
        }
    }

    pub(super) fn sync_toolbar(&self, window: &Window) {
        if let Some(menu) = self.menu() {
            menu.sync_home_settings(window);
            menu.sync_new_tab_page(window);
            menu.sync_tab_placement(window);
        }
        let Some(services) = self.toolbar_services() else {
            return;
        };
        let colors = self.appearance.get().concept();
        let changed = services.bookmark.sync(window, colors)
            | services.extensions_action.sync(window, colors)
            | services.downloads_action.sync(window, colors);
        if changed {
            window.layout();
        }
        self.refresh_toolbar_viewport(window);
    }

    fn restore_toolbar_action(&self, window: &Window, action: ToolbarAction) {
        if self.toolbar_live(window).is_some()
            && let Some(services) = self.toolbar_services()
        {
            services.action(action).focus(window);
        }
    }

    pub(super) fn restore_bookmark_toolbar(&self, window: &Window, source: &Button) -> bool {
        self.owns_bookmark_toolbar(window, source)
            && self.toolbar_services().is_some_and(|services| {
                services.bookmark.owns(window, source) && services.bookmark.focus(window)
            })
    }

    pub(super) fn dismiss_toolbar_bookmark(&self, window: &Window) {
        if let Some(menu) = self.menu() {
            menu.dismiss_toolbar_bookmark(window);
        }
    }

    pub(super) fn dismiss_toolbar_panels(&self, window: &Window) {
        if self
            .window_owner
            .get()
            .is_some_and(|owner| owner.owns(window))
            && let Some(services) = self.toolbar_services()
        {
            services.extensions.dismiss_panel(window, false);
            services.downloads.dismiss(false);
        }
    }

    fn dismiss_competing_toolbar_surfaces(&self, window: &Window) {
        self.dismiss_focus_timer(window);
        self.dismiss_history(false);
        self.dismiss_menu(window);
        self.dismiss_shelf(window);
        self.dismiss_find(window);
        self.dismiss_switcher(window);
        if let Some(list) = self.suggestions() {
            list.dismiss(window, navigation::address_text(window).as_deref());
        }
    }

    fn open_extensions_from_toolbar(self: &Rc<Self>, window: &Window, source: &Button) {
        if let Some((services, receipt)) =
            self.toolbar_action_source(window, source, ToolbarAction::Extensions)
        {
            services.downloads.dismiss(false);
            self.dismiss_competing_toolbar_surfaces(window);
            if self
                .toolbar_action_source(window, source, ToolbarAction::Extensions)
                .is_some_and(|(_, current)| current == receipt)
            {
                services.extensions.toggle_panel(window);
                self.refresh_toolbar_viewport(window);
            }
        }
    }

    fn open_downloads_from_toolbar(self: &Rc<Self>, window: &Window, source: &Button) {
        if let Some((services, receipt)) =
            self.toolbar_action_source(window, source, ToolbarAction::Downloads)
        {
            if services.downloads.is_open() {
                services.downloads.dismiss(true);
                return;
            }
            services.extensions.dismiss_panel(window, false);
            self.dismiss_competing_toolbar_surfaces(window);
            if self
                .toolbar_action_source(window, source, ToolbarAction::Downloads)
                .is_some_and(|(_, current)| current == receipt)
            {
                services.downloads.open(window);
            }
        }
    }

    fn toolbar_action_source(
        &self,
        window: &Window,
        source: &Button,
        action: ToolbarAction,
    ) -> Option<(Rc<ToolbarServices>, ToolbarReceipt)> {
        let services = self.toolbar_services()?;
        let (receipt, _) = self.toolbar_live(window)?;
        services
            .action(action)
            .owns(window, source)
            .then_some((services, receipt))
    }

    pub(super) fn record_attachment_not_saved(&self, window: &Window, tab: TabId, browser: i32) {
        if self
            .toolbar_live(window)
            .is_some_and(|(receipt, _)| receipt.tab == tab && receipt.browser == browser)
            && let Some(services) = self.toolbar_services()
        {
            services.downloads.record_not_saved(window);
        }
    }

    pub(super) fn on_accelerator(self: &Rc<Self>, window: &Window, command: i32) -> bool {
        match command {
            built_in_extensions::CLOSE_EXTENSIONS => self
                .toolbar_services()
                .is_some_and(|services| services.extensions.dismiss_panel(window, true)),
            downloads_panel::CLOSE_DOWNLOADS => {
                self.toolbar_live(window).is_some()
                    && self
                        .toolbar_services()
                        .is_some_and(|services| services.downloads.dismiss(true))
            }
            app_menu::OPEN_MENU => {
                self.app_menu_action(window, MenuAction::Toggle);
                true
            }
            app_menu::CLOSE_MENU => self.menu().is_some_and(|menu| menu.close(window, true)),
            link_shelf::CLOSE_SHELF => self.shelf().is_some_and(|shelf| shelf.close(window, true)),
            history_panel::CLOSE_HISTORY => self.dismiss_history(true),
            find_bar::OPEN_FIND | find_bar::OPEN_FIND_CASE => {
                if self.destroyed.get() || self.model.borrow().switcher_view().is_some() {
                    return false;
                }
                self.dismiss_toolbar_panels(window);
                self.dismiss_focus_timer(window);
                if let Some(menu) = self.menu() {
                    menu.close(window, true);
                }
                self.dismiss_history(false);
                self.dismiss_shelf(window);
                let mode = if command == find_bar::OPEN_FIND_CASE {
                    find_bar::Mode::MatchCase
                } else {
                    find_bar::Mode::IgnoreCase
                };
                self.find_bar().is_some_and(|bar| bar.open(window, mode))
            }
            tab_switcher::ESCAPE_PICKER => self.switcher_key(window, SwitcherKey::Cancel),
            tab_switcher::TOGGLE => {
                self.toggle_switcher(window);
                true
            }
            REOPEN_CLOSED_PAGE => {
                self.reopen_closed_page(window);
                true
            }
            NEW_TAB => {
                let page = self
                    .window_owner
                    .get()
                    .and_then(|owner| owner.new_tab_page(window))
                    .unwrap_or_default();
                self.dismiss_menu(window);
                let _ = self.open_with_blank_placement(
                    window,
                    page.address(),
                    self.blank_tab_placement.get(),
                );
                true
            }
            CLOSE_TAB => {
                self.dismiss_menu(window);
                self.dismiss_shelf(window);
                self.dismiss_find(window);
                self.dismiss_switcher(window);
                self.request_tab_close(window);
                true
            }
            CYCLE_TAB | CYCLE_PREVIOUS => {
                let direction = if command == CYCLE_PREVIOUS {
                    Cycle::Backward
                } else {
                    Cycle::Forward
                };
                let alternate = adjacent_tab(&self.model.borrow(), direction);
                if let Some(alternate) = alternate {
                    let no_close_pending = self.tab_closes.borrow().is_empty();
                    let immediate = if command == CYCLE_TAB && no_close_pending {
                        let target = self
                            .views
                            .borrow()
                            .iter()
                            .find(|tab| tab.id == alternate)
                            .map(|tab| tab.view.clone());
                        target
                            .as_ref()
                            .and_then(|view| CycleFocus::prepare(window, view))
                    } else {
                        None
                    };
                    self.activate_with_focus(window, alternate, immediate);
                }
                true
            }
            _ => false,
        }
    }

    fn suggestions(&self) -> Option<Rc<SuggestionList>> {
        self.address_suggestions.borrow().clone()
    }

    pub(super) fn tab_suggestions_setting(&self, window: &Window) -> Option<bool> {
        if window.client_area_bounds_in_screen().width < app_menu::TAB_SUGGESTIONS_CLIENT_MIN {
            return None;
        }
        let (owner, _) = self.normal_window_request_source(window)?;
        if !owner.is_normal() || !owner.owns(window) {
            return None;
        }
        Some(self.suggestions()?.live_rows_enabled())
    }

    pub(super) fn toggle_tab_suggestions(&self, window: &Window, source: &Button) {
        let Some(menu) = self
            .menu()
            .filter(|menu| menu.owns_tab_suggestions_button(window, source))
        else {
            return;
        };
        let Some(enabled) = self.tab_suggestions_setting(window) else {
            return;
        };
        if let Some(list) = self.suggestions() {
            list.set_live_rows_enabled(window, !enabled);
            menu.sync_tab_suggestions(window);
            window.layout();
        }
    }

    pub(super) fn address_focused(&self, window: &Window, text: &str) {
        self.dismiss_toolbar_panels(window);
        self.dismiss_work_picker(window);
        if let Some(list) = self.suggestions() {
            list.focused(window, text);
        }
    }

    pub(super) fn address_blurred(&self, window: &Window, text: &str) {
        if let Some(list) = self.suggestions() {
            list.dismiss(window, Some(text));
        }
    }

    pub(super) fn show_address_calculation(&self, window: &Window, result: Calculation) {
        if let Some(list) = self.suggestions() {
            list.show_calculation(window, result);
        }
    }

    pub(super) fn calculator_draft_is_current(&self, window: &Window) -> bool {
        self.suggestions()
            .is_some_and(|list| list.calculator_draft_is_current(window))
    }

    pub(super) fn dismiss_address_calculation(&self, window: &Window) {
        if let Some(list) = self.suggestions() {
            list.dismiss_calculator(window);
        }
    }

    /// Match typed address text against the other live tabs in this window.
    /// Reads only in-memory titles and current main-frame addresses.
    pub(super) fn address_edited(&self, window: &Window, text: &str) {
        if self.destroyed.get() {
            return;
        }
        let Some(list) = self.suggestions() else {
            return;
        };
        if !list.live_rows_enabled() {
            // The normal edit can still dismiss a previous calculator value.
            // It never builds candidates or queries any live tab URL here.
            list.dismiss_calculator(window);
            return;
        }
        let (active, entries) = self.address_candidates();
        let candidates: Vec<_> = entries
            .iter()
            .map(|(id, title, address)| OpenTab {
                id: *id,
                title,
                address,
            })
            .collect();
        list.edited(window, text, active, &candidates);
    }

    fn address_candidates(&self) -> (Option<TabId>, Vec<AddressCandidate>) {
        let (Ok(model), Ok(views), Ok(closes)) = (
            self.model.try_borrow(),
            self.views.try_borrow(),
            self.tab_closes.try_borrow(),
        ) else {
            return (None, Vec::new());
        };
        let strip = model.view(u32::MAX);
        let entries = strip
            .visible_tabs
            .iter()
            .filter(|tab| !closes.contains_key(&tab.id()))
            .map(|tab| {
                // Placeholder pages such as Start have no displayed address.
                let address = views
                    .iter()
                    .find(|view| view.id == tab.id())
                    .and_then(|view| view.view.browser())
                    .filter(|browser| browser.is_valid() != 0)
                    .map(|browser| navigation::displayed_address(&browser))
                    .unwrap_or_default();
                (tab.id(), tab.title().to_owned(), address)
            })
            .collect();
        (strip.active, entries)
    }

    /// Returns true when the visible suggestion list consumed the key.
    pub(super) fn address_key(&self, window: &Window, key: SuggestionKey) -> bool {
        let Some(list) = self.suggestions() else {
            return false;
        };
        match list.key(window, key) {
            SuggestionOutcome::Consumed => true,
            SuggestionOutcome::Continue => false,
            SuggestionOutcome::SwitchTo(id) => {
                self.switch_to_suggestion(window, id);
                true
            }
        }
    }

    pub(super) fn choose_address_suggestion(&self, window: &Window, source: &Button, index: usize) {
        let chosen = self
            .suggestions()
            .and_then(|list| list.choose(window, source, index));
        if let Some(id) = chosen {
            self.switch_to_suggestion(window, id);
        }
    }

    /// Explicit acceptance only: activate an existing live tab, never load.
    fn switch_to_suggestion(&self, window: &Window, id: TabId) {
        if self.destroyed.get()
            || window.is_closed() != 0
            || self.is_active(id)
            || self.tab_closes.borrow().contains_key(&id)
        {
            return;
        }
        let browser = self
            .views
            .borrow()
            .iter()
            .find(|tab| tab.id == id)
            .and_then(|tab| tab.view.browser());
        if browser.is_some_and(|browser| browser.is_valid() != 0) {
            self.activate(window, id);
        }
    }

    fn menu(&self) -> Option<AppMenu> {
        self.app_menu.borrow().clone()
    }

    pub(super) fn revoke_settings_on_close(&self, window: &Window) {
        if self
            .window_owner
            .get()
            .is_some_and(|owner| owner.owns(window))
            && let Some(menu) = self.menu()
        {
            menu.revoke_settings_controls_for_close(window);
        }
    }

    pub(super) fn dismiss_menu(&self, window: &Window) {
        if let Some(menu) = self.menu() {
            menu.close(window, false);
        }
    }

    pub(super) fn clear_page_info_identity(&self, window: &Window) {
        if self
            .window_owner
            .get()
            .is_some_and(|owner| owner.owns(window))
            && let Some(menu) = self.menu()
        {
            menu.clear_page_info_identity(window);
        }
    }

    pub(super) fn page_info(&self, window: &Window) -> Option<PageInfo> {
        let (owner, browser_id) = self.normal_window_request_source(window)?;
        if !owner.is_normal()
            || !owner.owns(window)
            || !self.tab_closes.try_borrow().ok()?.is_empty()
        {
            return None;
        }
        let model = self.model.try_borrow().ok()?;
        let tab = model.view(u32::MAX).active?;
        drop(model);
        let generation = self.link_generation.get();
        if generation == 0 || generation == u64::MAX {
            return None;
        }
        let (view, ticket, receipt) = {
            let views = self.views.try_borrow().ok()?;
            let live = views.iter().find(|live| live.id == tab)?;
            (live.view.clone(), live.ticket?, live.site_receipt.clone())
        };
        let browser = view.browser()?;
        let mut actual = window
            .view_for_id(navigation::ACTIVE_VIEW_ID)?
            .as_browser_view()?
            .browser()?;
        if !owner.has_browser(ticket, browser_id)
            || browser.is_valid() == 0
            || actual.is_valid() == 0
            || browser.identifier() != browser_id
            || browser.is_same(Some(&mut actual)) == 0
        {
            return None;
        }
        receipt.with_page_identity(&browser, |document, identity| {
            let still_current = {
                let views = self.views.try_borrow().ok()?;
                let live = views.iter().find(|live| live.id == tab)?;
                live.ticket == Some(ticket) && live.site_receipt.same_bookmark_stamp(&receipt)
            };
            if !still_current
                || self.link_generation.get() != generation
                || self.model.try_borrow().ok()?.view(u32::MAX).active != Some(tab)
                || self.normal_window_request_source(window)?.1 != browser_id
                || !owner.has_browser(ticket, browser_id)
                || !self.tab_closes.try_borrow().ok()?.is_empty()
            {
                return None;
            }
            Some(PageInfo {
                tab,
                browser: browser_id,
                ticket,
                document,
                generation,
                identity,
            })
        })
    }

    pub(super) fn open_about_from_toolbar(self: &Rc<Self>, window: &Window, source: &Button) {
        let Some((owner, browser)) = self.normal_window_request_source(window) else {
            return;
        };
        let owns_source = || {
            navigation::owns_about_toolbar(window, source)
                && self
                    .normal_window_request_source(window)
                    .is_some_and(|(current, id)| {
                        owner.is_normal()
                            && owner.owns(window)
                            && Rc::ptr_eq(owner, current)
                            && id == browser
                    })
        };
        let Some(menu) = self.menu().filter(|_| owns_source()) else {
            return;
        };
        let was_open = menu.is_open();
        if !was_open {
            // Use the existing narrow menu path for overlay cleanup.
            self.app_menu_action(window, MenuAction::Toggle);
        }
        if owns_source() && menu.show_about_from_toolbar(window) {
            return;
        }
        if !was_open {
            menu.close(window, false);
        }
    }

    #[cfg(target_os = "linux")]
    pub(super) fn bookmark_create_available(&self, window: &Window) -> bool {
        self.normal_window_request_source(window)
            .and_then(|(owner, _)| owner.bookmark_create_for(window))
            .is_some()
    }

    #[cfg(target_os = "linux")]
    pub(super) fn bookmark_create_status(&self, window: &Window) -> Option<SaveStatus> {
        let (owner, _) = self.normal_window_request_source(window)?;
        Some(owner.bookmark_create_for(window)?.1.status())
    }

    #[cfg(target_os = "linux")]
    pub(super) fn revoke_bookmark_create(&self, window: &Window) {
        if let Some(owner) = self.window_owner.get() {
            owner.revoke_bookmark_create(window);
        }
    }

    #[cfg(target_os = "linux")]
    pub(super) fn dismiss_bookmark_create_review(&self, window: &Window) {
        if let Some(menu) = self.menu() {
            menu.clear_bookmark_create(window, false);
        } else {
            self.revoke_bookmark_create(window);
        }
    }

    #[cfg(target_os = "linux")]
    pub(super) fn bookmark_create_action(
        &self,
        window: &Window,
        button: &Button,
        action: BookmarkCreateAction,
    ) {
        let Some(menu) = self.menu() else { return };
        let Some(panel) = menu.bookmark_create_control(window, button, action) else {
            return;
        };
        let candidate = if action == BookmarkCreateAction::Cancel {
            None
        } else {
            self.bookmark_save_capture(window)
        };
        let Some((owner, _)) = self.normal_window_request_source(window) else {
            return;
        };
        let Some((_, flow)) = owner.bookmark_create_for(window) else {
            return;
        };
        // Reacquire the exact live control after CEF getters; no worker
        // result processing or external call runs under a native view borrow.
        if menu
            .bookmark_create_control(window, button, action)
            .is_none()
        {
            return;
        }
        match action {
            BookmarkCreateAction::Review => {
                if let Some(view) = candidate.and_then(|candidate| flow.begin(candidate)) {
                    if panel.show_review(window, view) {
                        window.layout();
                        if !panel.focus_cancel(window) {
                            flow.revoke();
                            window.layout();
                            panel.focus_review();
                        }
                    } else {
                        flow.revoke();
                        window.layout();
                    }
                } else {
                    let status = flow.status();
                    if status == SaveStatus::Idle {
                        panel.unavailable_source();
                    } else {
                        panel.show_status(status);
                    }
                    window.layout();
                }
            }
            BookmarkCreateAction::Confirm(id) => {
                if panel.shown_review() == Some(id) {
                    if let Some(status) = flow.confirm(id, candidate) {
                        panel.show_status(status);
                        menu.focus_trigger();
                    } else {
                        panel.unavailable_source();
                        panel.focus_review();
                    }
                    window.layout();
                }
            }
            BookmarkCreateAction::Cancel => {
                flow.revoke();
                panel.show_status(flow.status());
                window.layout();
                panel.focus_review();
            }
        }
        menu.paint_bookmark_create();
    }

    #[cfg(target_os = "linux")]
    fn bookmark_save_capture(&self, window: &Window) -> Option<BookmarkSiteCapture> {
        let (owner, browser_id) = self.normal_window_request_source(window)?;
        let (window_id, _) = owner.bookmark_create_for(window)?;
        let browser_id = std::num::NonZeroI32::new(browser_id)?;
        let tab = self.model.try_borrow().ok()?.view(u32::MAX).active?;
        let (view, ticket, stamp) = {
            let views = self.views.try_borrow().ok()?;
            let entry = views.iter().find(|entry| entry.id == tab)?;
            (
                entry.view.clone(),
                entry.ticket?,
                entry.site_receipt.clone(),
            )
        };
        let browser = view.browser()?;
        let mut actual = window
            .view_for_id(navigation::ACTIVE_VIEW_ID)?
            .as_browser_view()?
            .browser()?;
        if !owner.has_browser(ticket, browser_id.get())
            || browser.is_valid() == 0
            || browser.identifier() != browser_id.get()
            || actual.is_valid() == 0
            || browser.is_same(Some(&mut actual)) == 0
        {
            return None;
        }
        let captured = stamp.with_bulk_address(&browser, |revision, raw| {
            let source = BookmarkSource {
                window: window_id,
                tab,
                browser: browser_id,
                document: std::num::NonZeroU64::new(revision)?,
            };
            BookmarkCapture::from_live_root(source, raw, super::link_shelf::eligible_root)
        })?;
        if self.normal_window_request_source(window)?.1 != browser_id.get()
            || self.model.try_borrow().ok()?.view(u32::MAX).active != Some(tab)
            || !owner.has_browser(ticket, browser_id.get())
            || owner.bookmark_create_for(window)?.0 != window_id
        {
            return None;
        }
        self.views
            .try_borrow()
            .ok()?
            .iter()
            .find(|entry| entry.id == tab && entry.ticket == Some(ticket))?
            .site_receipt
            .same_bookmark_stamp(&stamp)
            .then_some(captured)
    }

    pub(super) fn bookmark_preview(&self, window: &Window) -> Option<&BookmarkPreview> {
        let (owner, _) = self.normal_window_request_source(window)?;
        owner.bookmark_preview_for(window)
    }

    pub(super) fn bookmark_toolbar_ready(&self, window: &Window) -> bool {
        self.bookmark_preview(window).is_some()
    }

    pub(super) fn owns_bookmark_toolbar(&self, window: &Window, source: &Button) -> bool {
        navigation::owns_toolbar_action(window, ToolbarAction::Bookmark, source)
            && self.toolbar_live(window).is_some()
            && self.bookmark_toolbar_ready(window)
    }

    pub(super) fn open_bookmark_from_toolbar(self: &Rc<Self>, window: &Window, source: &Button) {
        let Some((owner, browser)) = self.normal_window_request_source(window) else {
            return;
        };
        let owns_source = || {
            self.owns_bookmark_toolbar(window, source)
                && self
                    .normal_window_request_source(window)
                    .is_some_and(|(current, id)| Rc::ptr_eq(owner, current) && id == browser)
        };
        let Some(menu) = self.menu().filter(|_| owns_source()) else {
            return;
        };
        let was_open = menu.is_open();
        if !was_open {
            // Use the same path as the ordinary Menu for other overlays.
            self.app_menu_action(window, MenuAction::Toggle);
        }
        if owns_source() && menu.show_bookmark_from_toolbar(window, source) {
            return;
        }
        if !was_open && owns_source() {
            menu.close(window, true);
        }
    }

    pub(super) fn toggle_bookmarks_from_menu(&self, window: &Window, source: &Button) {
        let Some(menu) = self.menu().filter(AppMenu::is_open) else {
            return;
        };
        if let Some(preview) = self.bookmark_preview(window) {
            menu.toggle_bookmark_preview(window, source, preview);
        } else {
            menu.dismiss_bookmark_preview(window);
        }
    }

    pub(super) fn dismiss_bookmark_preview(&self, window: &Window) {
        if let Some(menu) = self.menu() {
            menu.dismiss_bookmark_preview(window);
        }
    }

    fn history(&self) -> Option<HistoryPanel> {
        self.history.borrow().clone()
    }

    pub(super) fn dismiss_history(&self, restore_focus: bool) -> bool {
        self.history()
            .is_some_and(|panel| panel.dismiss(restore_focus))
    }

    pub(super) fn open_history_from_button(self: &Rc<Self>, window: &Window, button: &Button) {
        if self.destroyed.get() {
            return;
        }
        let Some(menu) = self.menu().filter(AppMenu::is_open) else {
            return;
        };
        let expected = menu.history_button();
        let Some(intent) = HistoryIntent::from_button_press(button, &expected) else {
            return;
        };
        let snapshot = intent.capture(|window| self.history_owner(window));
        if !menu.close(window, false) {
            return;
        }
        self.dismiss_shelf(window);
        self.dismiss_find(window);
        self.dismiss_switcher(window);
        let panel = self.history().or_else(|| {
            let owner = Rc::downgrade(self);
            let panel = HistoryPanel::build(move |_| {
                if let Some(menu) = owner.upgrade().and_then(|tabs| tabs.menu()) {
                    menu.focus_trigger();
                }
            })?;
            // The full-width body is direct; the browsing deck is nested beside the rail.
            let body = window.view_for_id(CONTENT_BODY)?;
            if !panel.attach_before(window, &body) {
                return None;
            }
            *self.history.borrow_mut() = Some(panel.clone());
            Some(panel)
        });
        if !panel.is_some_and(|panel| panel.open(window, snapshot)) {
            menu.focus_trigger();
        }
    }

    fn shelf(&self) -> Option<Rc<LinkShelf>> {
        self.shelf.borrow().clone()
    }

    pub(super) fn dismiss_shelf(&self, window: &Window) {
        if let Some(shelf) = self.shelf() {
            shelf.close(window, false);
        }
    }

    pub(super) fn revoke_shelf_scope_move(&self, window: &Window) {
        if self.destroyed.get()
            || !self
                .window_owner
                .get()
                .is_some_and(|owner| owner.is_normal() && owner.owns(window))
        {
            return;
        }
        if let Some(shelf) = self.shelf() {
            shelf.revoke_scope_move(window);
        }
    }

    fn can_open_tab(&self) -> bool {
        !self.destroyed.get()
            && self.views.borrow().len() < MAX_TABS
            && self.browsers.borrow().len() < MAX_TABS
    }

    pub(super) fn focus_timer_owner(&self, window: &Window) -> Option<WindowId> {
        if self.destroyed.get() {
            return None;
        }
        self.window_owner.get()?.focus_timer_key(window)
    }

    pub(super) fn focus_timer_panel(&self) -> Option<Rc<FocusPanel>> {
        self.focus_timer.try_borrow().ok()?.clone()
    }

    pub(super) fn dismiss_focus_timer(&self, window: &Window) {
        if let Some(timer) = self.focus_timer_panel() {
            timer.hide(window);
        }
    }

    pub(super) fn focus_timer_done(&self, window: &Window) {
        if self.focus_timer_owner(window).is_some()
            && let Some(menu) = self.menu()
        {
            menu.focus_trigger();
        }
    }

    pub(super) fn open_focus_timer(self: &Rc<Self>, window: &Window, source: &Button) {
        let Some(owner) = self.focus_timer_owner(window) else {
            return;
        };
        let Some(menu) = self.menu() else {
            return;
        };
        if !menu.accepts_focus_timer(window, source) || !menu.close(window, false) {
            return;
        }
        if self.focus_timer_owner(window) != Some(owner) || !focus_timer::fits(window) {
            return;
        }
        let timer = self.focus_timer_panel().or_else(|| {
            let timer = Rc::new(FocusPanel::build(
                Rc::downgrade(self),
                owner,
                self.appearance.get(),
            )?);
            if !timer.attach_before(window, &window.view_for_id(CONTENT_BODY)?)
                || self.focus_timer_owner(window) != Some(owner)
                || !focus_timer::fits(window)
            {
                timer.remove_if_attached(window);
                return None;
            }
            {
                let Ok(mut slot) = self.focus_timer.try_borrow_mut() else {
                    timer.remove_if_attached(window);
                    return None;
                };
                if slot.is_some() {
                    drop(slot);
                    timer.remove_if_attached(window);
                    return None;
                }
                *slot = Some(timer.clone());
            }
            Some(timer)
        });
        if !timer.is_some_and(|timer| timer.show(self, window)) {
            self.focus_timer_done(window);
        }
    }

    pub(super) fn app_menu_action(self: &Rc<Self>, window: &Window, action: MenuAction) {
        if self.destroyed.get() {
            return;
        }
        let Some(menu) = self.menu() else {
            return;
        };
        if action == MenuAction::Toggle {
            self.dismiss_toolbar_panels(window);
            self.dismiss_focus_timer(window);
            self.dismiss_history(false);
            if !menu.close(window, true) {
                self.dismiss_shelf(window);
                self.dismiss_find(window);
                self.dismiss_switcher(window);
                let can_open_window = self
                    .normal_window_request_source(window)
                    .is_some_and(|(owner, id)| owner.can_request_normal_window(window, id));
                menu.open(window, self.can_open_tab(), can_open_window);
            }
            return;
        }
        if action == MenuAction::TabBarAppearance {
            if menu.is_open() {
                let next = self.appearance.get().toggled();
                self.appearance.set(next);
                if let Some(suggestions) = self.suggestions() {
                    suggestions.set_appearance(window, next);
                }
                menu.set_tab_bar_appearance(next);
                self.update_labels(window);
                self.sync_toolbar(window);
            }
            return;
        }
        if !menu.close(window, true) {
            return;
        }
        let command = match action {
            MenuAction::Toggle | MenuAction::TabBarAppearance => return,
            MenuAction::NewTab => NEW_TAB,
            MenuAction::NewWindow => {
                if let Some((owner, id)) = self.normal_window_request_source(window) {
                    owner.request_normal_window(window, id);
                }
                return;
            }
            MenuAction::Find => find_bar::OPEN_FIND,
            MenuAction::CloseTab => CLOSE_TAB,
            MenuAction::TabSwitcher => tab_switcher::TOGGLE,
            MenuAction::Links => {
                if let Some(shelf) = self.shelf() {
                    shelf.open(window);
                }
                return;
            }
        };
        self.on_accelerator(window, command);
    }

    pub(super) fn tab_order_targets(&self, window: &Window) -> Option<[Option<TabOrderTarget>; 2]> {
        let (owner, browser_id) = self.normal_window_request_source(window)?;
        if !owner.is_normal()
            || !owner.owns(window)
            || !self.tab_closes.try_borrow().ok()?.is_empty()
        {
            return None;
        }
        let model = self.model.try_borrow().ok()?;
        let ordered = model.view(u32::MAX);
        let tab = ordered.active?;
        let live = self.browsers.try_borrow().ok()?;
        if model.switcher_view().is_some() || live.len() != ordered.tab_count {
            return None;
        }
        Some(app_menu::TAB_ORDER_DIRECTIONS.map(|direction| {
            let (from, to) = model.active_move_positions(direction)?;
            let neighbor = ordered.visible_tabs.get(to)?.id();
            live.contains(&neighbor).then_some(TabOrderTarget {
                tab,
                browser_id,
                neighbor,
                from,
                to,
            })
        }))
    }

    pub(super) fn move_tab_from_menu(
        &self,
        window: &Window,
        source: &Button,
        direction: TabMove,
        shown: TabOrderTarget,
    ) {
        let Some(menu) = self.menu() else {
            return;
        };
        let slot = app_menu::tab_order_slot(direction);
        let still_current = || {
            self.tab_order_targets(window)
                .and_then(|targets| targets[slot])
                .is_some_and(|target| target.same_move(shown))
        };
        if !menu.owns_tab_order_button(window, source, direction, shown)
            || !still_current()
            || !menu.close(window, true)
            || !still_current()
        {
            return;
        }
        let _ = self.move_active_tab(window, shown.tab, direction);
    }

    fn with_open_page_address<T>(
        &self,
        window: &Window,
        accept: impl FnOnce(OpenPageTarget, &str) -> Option<T>,
    ) -> Option<T> {
        if currently_on(ThreadId::UI) == 0
            || self.destroyed.get()
            || window.is_valid() == 0
            || !self.tab_closes.try_borrow().ok()?.is_empty()
            || window.client_area_bounds_in_screen().width < app_menu::OPEN_PAGE_CLIENT_MIN
            || self.views.try_borrow().ok()?.len() >= MAX_TABS
            || self.browsers.try_borrow().ok()?.len() >= MAX_TABS
            || self.history().is_some_and(|panel| panel.is_open())
            || self.find_bar().is_some_and(|bar| bar.is_open())
            || self.shelf().is_some_and(|shelf| shelf.is_open())
        {
            return None;
        }
        let (owner, browser_id) = self.normal_window_request_source(window)?;
        if !owner.is_normal() || !owner.owns(window) {
            return None;
        }
        let tab = {
            let model = self.model.try_borrow().ok()?;
            if model.switcher_view().is_some() {
                return None;
            }
            model.view(u32::MAX).active?
        };
        let generation = self.link_generation.get();
        if generation == 0 || generation == u64::MAX {
            return None;
        }
        let (view, ticket, receipt) = {
            let views = self.views.try_borrow().ok()?;
            let live = views.iter().find(|live| live.id == tab)?;
            (live.view.clone(), live.ticket?, live.site_receipt.clone())
        };
        let browser = view.browser()?;
        let mut actual = window
            .view_for_id(navigation::ACTIVE_VIEW_ID)?
            .as_browser_view()?
            .browser()?;
        if !owner.has_browser(ticket, browser_id)
            || browser.is_valid() == 0
            || actual.is_valid() == 0
            || browser.identifier() != browser_id
            || browser.is_same(Some(&mut actual)) == 0
        {
            return None;
        }
        receipt.with_plain_page_address(&browser, |document, address| {
            let still_current = {
                let views = self.views.try_borrow().ok()?;
                let live = views.iter().find(|live| live.id == tab)?;
                live.ticket == Some(ticket) && live.site_receipt.same_bookmark_stamp(&receipt)
            };
            if !still_current
                || self.link_generation.get() != generation
                || self.model.try_borrow().ok()?.view(u32::MAX).active != Some(tab)
                || self.normal_window_request_source(window)?.1 != browser_id
            {
                return None;
            }
            accept(
                OpenPageTarget {
                    tab,
                    browser_id,
                    ticket,
                    document,
                    generation,
                },
                address,
            )
        })
    }

    pub(super) fn open_page_target(&self, window: &Window) -> Option<OpenPageTarget> {
        self.with_open_page_address(window, |target, _| Some(target))
    }

    pub(super) fn revoke_open_page_copy(&self, window: &Window) {
        if self
            .window_owner
            .get()
            .is_some_and(|owner| owner.owns(window))
            && let Some(menu) = self.menu()
        {
            menu.revoke_open_page_copy();
        }
    }

    pub(super) fn queue_open_page_copy(
        self: &Rc<Self>,
        window: &Window,
        button: &Button,
        target: OpenPageTarget,
        epoch: u64,
    ) {
        if !self
            .menu()
            .is_some_and(|menu| menu.owns_open_page_copy(window, button, target, epoch))
            || self.open_page_target(window) != Some(target)
            || self.open_page_pending.replace(true)
        {
            return;
        }
        let mut task = OpenPageCopy::new(Rc::downgrade(self), button.clone(), target, epoch);
        if post_task(ThreadId::UI, Some(&mut task)) == 0 {
            self.open_page_pending.set(false);
        }
    }

    fn finish_open_page_copy(self: &Rc<Self>, button: &Button, target: OpenPageTarget, epoch: u64) {
        if !self.open_page_pending.replace(false) {
            return;
        }
        let Some((window, browser_id)) = self.normal_window_source() else {
            return;
        };
        let Some(menu) = self.menu() else {
            return;
        };
        if browser_id != target.browser_id
            || !menu.owns_open_page_copy(&window, button, target, epoch)
            || self.open_page_target(&window) != Some(target)
            || !menu.close(&window, false)
        {
            return;
        }
        // Keep the URL out of UI state and tasks. Closing can re-enter Views,
        // so qualify the same document again after the Menu has closed.
        let _ = self.with_open_page_address(&window, |current, address| {
            if current == target && menu.remains_closed_after_open_page_copy(epoch) {
                self.open_after_menu_closed(&window, address)
            } else {
                None
            }
        });
    }

    pub(super) fn request_normal_window_from_page(
        &self,
        window: &Window,
        tab: TabId,
        browser_id: i32,
    ) -> bool {
        let Some((owner, current)) = self.normal_window_request_source(window) else {
            return false;
        };
        let Some(source) = self.page_window_source(window, tab) else {
            return false;
        };
        if browser_id != current {
            return false;
        }
        owner.request_normal_window_from_page(window, browser_id, source);
        true
    }

    pub(super) fn request_normal_window_close_from_page(
        self: &Rc<Self>,
        window: &Window,
        tab: TabId,
        browser_id: i32,
    ) -> bool {
        if !self
            .normal_window_request_source(window)
            .is_some_and(|(_, current)| current == browser_id)
        {
            return false;
        }
        let Some(source) = self.page_window_close_source(window, tab) else {
            return false;
        };
        let Some(ticket) = self.window_close_from_page.reserve() else {
            return false;
        };
        let mut task =
            CloseNormalWindowFromPage::new(Rc::downgrade(self), ticket, browser_id, source);
        if post_task(ThreadId::UI, Some(&mut task)) == 0 {
            self.window_close_from_page.take(ticket);
            return false;
        }
        true
    }

    fn page_window_close_source(&self, window: &Window, tab: TabId) -> Option<PageWindowSource> {
        if !self.tab_closes.try_borrow().ok()?.is_empty() {
            return None;
        }
        let source = self.page_window_source(window, tab)?;
        let browser = window
            .view_for_id(navigation::ACTIVE_VIEW_ID)?
            .as_browser_view()?
            .browser()?;
        let frame = browser.main_frame()?;
        let entry = browser.host()?.visible_navigation_entry()?;
        if frame.is_valid() == 0 || frame.is_main() == 0 || entry.is_valid() == 0 {
            return None;
        }
        // A visible error, pending or destination-only entry is not a
        // successful committed page. This comparison never stores an address.
        // This is not a replay, so it does not infer the page's request method.
        let status = entry.http_status_code();
        if !(200..300).contains(&status) || matches!(status, 204 | 205) {
            return None;
        }
        let committed = CefString::from(&entry.url()).to_string();
        let current = CefString::from(&frame.url()).to_string();
        (committed == current).then_some(source)
    }

    fn finish_normal_window_close_from_page(
        &self,
        ticket: u64,
        browser_id: i32,
        source: PageWindowSource,
    ) {
        if !self.window_close_from_page.take(ticket) {
            return;
        }
        let Some((window, current)) = self.normal_window_source() else {
            return;
        };
        if current == browser_id
            && self.page_window_close_source(&window, source.tab) == Some(source)
        {
            // Normal host close, including CEF's existing per-browser
            // beforeunload handling. No extra close call if the user vetoes it.
            window.close();
        }
    }

    pub(super) fn keeps_page_window_source(
        &self,
        window: &Window,
        source: PageWindowSource,
    ) -> bool {
        self.page_window_source(window, source.tab) == Some(source)
    }

    fn page_window_source(&self, window: &Window, tab: TabId) -> Option<PageWindowSource> {
        let owner = self.window_owner.get()?;
        let generation = self.link_generation.get();
        let model = self.model.try_borrow().ok()?;
        if !owner.is_normal()
            || !owner.owns(window)
            || generation == u64::MAX
            || model.view(u32::MAX).active != Some(tab)
            || model.switcher_view().is_some()
        {
            return None;
        }
        drop(model);
        if self.menu().is_some_and(|menu| menu.is_open())
            || self.history().is_some_and(|panel| panel.is_open())
            || self.find_bar().is_some_and(|bar| bar.is_open())
            || self.shelf().is_some_and(|shelf| shelf.is_open())
        {
            return None;
        }

        // The BrowserView must actually own focus. An address/control focus
        // can never forward this request, even while its page is still drawn.
        let page = window
            .view_for_id(navigation::ACTIVE_VIEW_ID)?
            .as_browser_view()?;
        let browser = page.browser()?;
        if page.is_drawn() == 0
            || page.has_focus() == 0
            || browser.is_valid() == 0
            || browser.has_document() == 0
            || browser.is_loading() != 0
        {
            return None;
        }
        let frame = browser.main_frame()?;
        if frame.is_valid() == 0 || frame.is_main() == 0 {
            return None;
        }
        // Not Start or internal documents. This observation does not
        // save/replay the address or pass it to the newly opened window.
        let address = url::Url::parse(&CefString::from(&frame.url()).to_string()).ok()?;
        (matches!(address.scheme(), "http" | "https") && address.has_host())
            .then_some(PageWindowSource { tab, generation })
    }

    pub(super) fn new_tab_page_source(
        &self,
        window: &Window,
    ) -> Option<(ToolbarReceipt, symul::launch::NewTabPage)> {
        let (receipt, _) = self.toolbar_live(window)?;
        let page = self.window_owner.get()?.new_tab_page(window)?;
        Some((receipt, page))
    }

    pub(super) fn queue_new_tab_page(
        self: &Rc<Self>,
        window: &Window,
        source: &Button,
        expected: (ToolbarReceipt, symul::launch::NewTabPage),
    ) {
        let Some(menu) = self.menu() else { return };
        if self.new_tab_page_source(window) != Some(expected)
            || !menu.claim_new_tab_page(window, source, expected)
        {
            return;
        }
        let mut task = FinishNewTabPage::new(Rc::downgrade(self), source.clone(), expected);
        if post_task(ThreadId::UI, Some(&mut task)) == 0 {
            menu.unclaim_new_tab_page(window, source, expected);
        }
    }

    fn finish_new_tab_page(
        &self,
        source: &Button,
        expected: (ToolbarReceipt, symul::launch::NewTabPage),
    ) {
        let Some(window) = source.window() else {
            return;
        };
        let Some(menu) = self.menu() else { return };
        if !menu.owns_new_tab_page(&window, source, expected)
            || self.new_tab_page_source(&window) != Some(expected)
            || !menu.close(&window, true)
            || menu.is_open()
            || !app_menu::new_tab_page_fits(&window)
            || self.new_tab_page_source(&window) != Some(expected)
        {
            return;
        }
        if let Some(owner) = self.window_owner.get() {
            let _ = owner.toggle_new_tab_page(&window, expected.1);
        }
    }

    pub(super) fn tab_placement_source(&self, window: &Window) -> Option<TabPlacementTarget> {
        let (receipt, _) = self.toolbar_live(window)?;
        Some((receipt, self.blank_tab_placement.get()))
    }

    pub(super) fn queue_tab_placement(
        self: &Rc<Self>,
        window: &Window,
        source: &Button,
        expected: TabPlacementTarget,
    ) {
        let Some(menu) = self.menu() else { return };
        if self.tab_placement_source(window) != Some(expected)
            || !menu.claim_tab_placement(window, source, expected)
        {
            return;
        }
        let mut task = FinishTabPlacement::new(Rc::downgrade(self), source.clone(), expected);
        if post_task(ThreadId::UI, Some(&mut task)) == 0 {
            menu.finish_tab_placement_claim(window, source, expected);
        }
    }

    fn finish_tab_placement(&self, source: &Button, expected: TabPlacementTarget) {
        let Some(window) = source.window() else {
            return;
        };
        let Some(menu) = self.menu() else { return };
        if !menu.finish_tab_placement_claim(&window, source, expected)
            || self.tab_placement_source(&window) != Some(expected)
            || !menu.close(&window, true)
            || menu.is_open()
            || !app_menu::tab_placement_fits(&window)
            || window.is_active() == 0
            || self.tab_placement_source(&window) != Some(expected)
        {
            return;
        }
        self.blank_tab_placement.set(expected.1.toggle());
    }

    pub(super) fn home_settings_source(&self, window: &Window) -> Option<(ToolbarReceipt, u64)> {
        let (receipt, _) = self.toolbar_live(window)?;
        let generation = self.link_generation.get();
        (generation != u64::MAX).then_some((receipt, generation))
    }

    pub(super) fn set_session_home(
        &self,
        window: &Window,
        expected: (ToolbarReceipt, u64),
        destination: Option<url::Url>,
    ) -> bool {
        if self.home_settings_source(window) != Some(expected) {
            return false;
        }
        self.window_owner
            .get()
            .is_some_and(|owner| owner.set_session_home(window, destination))
    }

    pub(super) fn owned_home_destination(&self, window: &Window, browser: i32) -> Option<String> {
        let (owner, current) = self.normal_window_request_source(window)?;
        if current != browser {
            return None;
        }
        owner.home_for(window)
    }

    fn normal_window_request_source(&self, supplied: &Window) -> Option<(&Rc<WindowOwner>, i32)> {
        let owner = self.window_owner.get()?;
        let (actual, id) = self.normal_window_source()?;
        let mut supplied_view = View::from(supplied);
        (actual.is_same(Some(&mut supplied_view)) != 0).then_some((owner, id))
    }

    pub(super) fn owned_page_audio_browser(&self, window: &Window) -> Option<Browser> {
        let (owner, expected) = self.normal_window_request_source(window)?;
        if !owner.is_normal() || !owner.owns(window) {
            return None;
        }
        let browser = window
            .view_for_id(navigation::ACTIVE_VIEW_ID)?
            .as_browser_view()?
            .browser()?;
        (browser.is_valid() != 0 && browser.identifier() == expected).then_some(browser)
    }

    // Read only an exact currently mounted browser. This does not consult the
    // omnibox, a captured Window handle, another tab, or a global active window.
    pub(super) fn normal_window_source(&self) -> Option<(Window, i32)> {
        if currently_on(ThreadId::UI) == 0 || self.destroyed.get() {
            return None;
        }
        let id = self.model.try_borrow().ok()?.view(u32::MAX).active?;
        if self.tab_closes.try_borrow().ok()?.contains_key(&id)
            || !self.browsers.try_borrow().ok()?.contains(&id)
        {
            return None;
        }
        let view = self
            .views
            .try_borrow()
            .ok()?
            .iter()
            .find(|entry| entry.id == id)?
            .view
            .clone();
        if view.is_valid() == 0 || view.is_attached() == 0 || view.is_drawn() == 0 {
            return None;
        }
        let window = view.window()?;
        if window.is_valid() == 0 || window.is_closed() != 0 || window.is_active() == 0 {
            return None;
        }
        let mut actual_view = View::from(&view);
        let mut deck = window.view_for_id(CONTENT_DECK)?;
        if view.parent_view()?.is_same(Some(&mut deck)) == 0
            || window
                .view_for_id(navigation::ACTIVE_VIEW_ID)?
                .is_same(Some(&mut actual_view))
                == 0
        {
            return None;
        }
        let mut browser = view.browser()?;
        if browser.is_valid() == 0
            || browser_view_get_for_browser(Some(&mut browser))?.is_same(Some(&mut actual_view))
                == 0
        {
            return None;
        }
        Some((window, browser.identifier()))
    }

    fn find_bar(&self) -> Option<FindBar> {
        self.find_bar.borrow().clone()
    }

    pub(super) fn step_live_find(&self, window: &Window, field: &Textfield, forward: bool) -> bool {
        let step = || -> Option<()> {
            let bar = self.find_bar()?;
            if !bar.is_open() {
                return None;
            }
            let (owner, browser_id) = self.normal_window_request_source(window)?;
            if !owner.is_normal()
                || !owner.owns(window)
                || self.menu().is_some_and(|menu| menu.is_open())
                || self.history().is_some_and(|panel| panel.is_open())
                || self.shelf().is_some_and(|shelf| shelf.is_open())
                || self
                    .focus_timer_panel()
                    .is_some_and(|timer| timer.has_command_focus())
            {
                return None;
            }
            let tab = {
                let model = self.model.try_borrow().ok()?;
                if model.switcher_view().is_some() {
                    return None;
                }
                model.view(u32::MAX).active?
            };
            let (view, ticket, receipt) = {
                let views = self.views.try_borrow().ok()?;
                let live = views.iter().find(|live| live.id == tab)?;
                (live.view.clone(), live.ticket?, live.site_receipt.clone())
            };
            let browser = view.browser()?;
            if browser.identifier() != browser_id
                || browser.has_document() == 0
                || !owner.has_browser(ticket, browser_id)
            {
                return None;
            }
            // The existing completion witness rejects pending, failed or
            // ambiguous documents. No address is passed on or saved.
            receipt.with_bulk_address(&browser, |_, _| {
                bar.step_from_shortcut(window, &browser, field, forward)
            })
        };
        step().is_some()
    }

    pub(super) fn dismiss_find_from_focused_button(&self, window: &Window) -> bool {
        self.find_bar
            .try_borrow()
            .ok()
            .and_then(|bar| bar.clone())
            .is_some_and(|bar| bar.dismiss_from_focused_button(window))
    }

    pub(super) fn dismiss_find(&self, window: &Window) {
        if let Some(bar) = self.find_bar() {
            bar.dismiss(window, false);
        }
    }

    pub(super) fn link_menu_handler(self: &Rc<Self>, id: TabId) -> ContextMenuHandler {
        self.link_menu.handler(Rc::downgrade(self), id)
    }

    fn advance_link_generation(&self) {
        let generation = self.link_generation.get();
        self.link_generation.set(generation.saturating_add(1));
    }

    pub(super) fn invalidate_link_context(&self, id: TabId) {
        if self.is_active(id) {
            self.advance_link_generation();
        }
    }

    pub(super) fn link_menu_owner(&self, id: TabId) -> Option<(Browser, u64)> {
        let generation = self.link_generation.get();
        if generation == u64::MAX || !self.is_active(id) || !self.can_open_tab() {
            return None;
        }
        let browser = self
            .views
            .borrow()
            .iter()
            .find(|entry| entry.id == id)?
            .view
            .browser()?;
        (browser.is_valid() != 0).then_some((browser, generation))
    }

    pub(super) fn open_link_menu_target(self: &Rc<Self>, window: &Window, target: &str) {
        let _ = self.open(window, target);
    }

    pub(super) fn find_handler(&self) -> Option<FindHandler> {
        self.find_bar().map(|bar| bar.handler())
    }

    pub(super) fn find_document_changed(&self, browser: &mut Browser) {
        if let Some(bar) = self.find_bar() {
            bar.document_changed(browser);
        }
    }

    fn open(self: &Rc<Self>, window: &Window, address: &str) -> Option<()> {
        self.dismiss_menu(window);
        self.open_after_menu_closed(window, address)
    }

    fn open_after_menu_closed(self: &Rc<Self>, window: &Window, address: &str) -> Option<()> {
        self.open_with_blank_placement(window, address, BlankTabPlacement::End)
    }

    fn open_with_blank_placement(
        self: &Rc<Self>,
        window: &Window,
        address: &str,
        placement: BlankTabPlacement,
    ) -> Option<()> {
        if !self.can_open_tab() {
            return None;
        }
        self.dismiss_toolbar_panels(window);
        let strip = window.view_for_id(TAB_STRIP)?.as_panel()?;
        let deck = window.view_for_id(CONTENT_DECK)?.as_panel()?;
        let deck_layout = content_deck::layout(&deck)?;
        let owner = self.window_owner.get();
        if owner.is_none() && !cfg!(test) {
            return None;
        }
        let (id, insert_child, prior) = if placement == BlankTabPlacement::BesideActive {
            // The model and compact native strip must agree before inserting
            // their new label. Never attach the BrowserView a second time.
            let (receipt, _) = self.toolbar_live(window)?;
            let mut model = self.model.try_borrow_mut().ok()?;
            let total = model.view(u32::MAX).tab_count;
            if self.views.try_borrow().ok()?.len() != total
                || strip.child_view_count() != total + FIXED_STRIP_CONTROLS
                || model.view(u32::MAX).active != Some(receipt.tab)
            {
                return None;
            }
            let (id, index) = model.open_blank_tab(placement)?;
            // The live view limit above bounds this position to the small
            // native strip; no external index reaches CEF.
            (
                id,
                Some((index + FIXED_STRIP_CONTROLS) as i32),
                Some(receipt.tab),
            )
        } else {
            (self.model.borrow_mut().open_tab("")?, None, None)
        };
        let discard = || {
            let mut model = self.model.borrow_mut();
            model.close_tab(id);
            if let Some(prior) = prior {
                model.activate_tab(prior);
            }
        };
        let ticket = if let Some(owner) = owner {
            let Some(ticket) = owner.reserve_browser(window) else {
                discard();
                return None;
            };
            Some(ticket)
        } else {
            None
        };
        let mut button_delegate = TabButton::new(Rc::downgrade(self), id);
        let button = label_button_create(
            Some(&mut button_delegate),
            Some(&CefString::from("Untitled tab")),
        );
        let mut client = PageClient::new(Rc::downgrade(self), id, ticket);
        let mut view_delegate = PageViewStyle::new(Rc::downgrade(self));
        let view = button.as_ref().and_then(|_| {
            browser_view_create(
                Some(&mut client),
                Some(&CefString::from(address)),
                Some(&BrowserSettings::default()),
                None,
                None,
                Some(&mut view_delegate),
            )
        });
        let (Some(button), Some(view)) = (button, view) else {
            // The BrowserView factory only prepares a view; no native browser
            // can be created before a successful attach.
            if let (Some(owner), Some(ticket)) = (owner, ticket) {
                owner.abort_browser(ticket);
            }
            discard();
            return None;
        };
        self.dismiss_shelf(window);
        self.dismiss_find(window);
        if let Some(position) = insert_child {
            let mut chip = View::from(&button);
            strip.add_child_view_at(Some(&mut chip), position);
            if !chip_at(&strip, position, &mut chip) {
                if chip
                    .parent_view()
                    .is_some_and(|mut parent| strip.is_same(Some(&mut parent)) != 0)
                {
                    strip.remove_child_view(Some(&mut chip));
                }
                if let (Some(owner), Some(ticket)) = (owner, ticket) {
                    owner.abort_browser(ticket);
                }
                discard();
                return None;
            }
        }
        self.views.borrow_mut().push(LiveView {
            id,
            button: button.clone(),
            view: view.clone(),
            site_receipt: SiteReceipt::default(),
            ticket,
        });
        if insert_child.is_none() {
            strip.add_child_view(Some(&mut View::from(&button)));
        }
        content_deck::mount(&deck, &deck_layout, &view);
        if let (Some(owner), Some(ticket)) = (owner, ticket) {
            // The pinned Alloy Views adapter creates and sends OnAfterCreated
            // in the attach stack, not a later create task.
            if let Some(browser) = view.browser() {
                if browser.is_valid() == 0 || !owner.has_browser(ticket, browser.identifier()) {
                    window_lifetime_host::inconsistent("attached browser has no creation receipt");
                }
            } else {
                let removed = {
                    let mut views = self.views.borrow_mut();
                    views
                        .iter()
                        .position(|entry| entry.id == id)
                        .map(|index| views.remove(index))
                };
                if let Some(mut parent) = view.parent_view()
                    && deck.is_same(Some(&mut parent)) != 0
                {
                    deck.remove_child_view(Some(&mut View::from(&view)));
                }
                strip.remove_child_view(Some(&mut View::from(&button)));
                drop(removed);
                if view.parent_view().is_some() || view.browser().is_some() {
                    window_lifetime_host::inconsistent("uncreated browser view did not detach");
                }
                owner.abort_browser(ticket);
                discard();
                return None;
            }
        }
        self.present(window, true);
        Some(())
    }

    fn rail_control_receipt(
        &self,
        window: &Window,
        id: TabId,
        hit: &Button,
        close: bool,
    ) -> Option<RailCloseReceipt> {
        if currently_on(ThreadId::UI) == 0
            || self.destroyed.get()
            || window.is_valid() == 0
            || window.is_closed() != 0
            || window.is_active() == 0
            || !concept_titlebar::fits(window)
            || self.menu().is_some_and(|menu| menu.is_open())
            || self.shelf().is_some_and(|shelf| shelf.is_open())
        {
            return None;
        }
        let owner = self
            .window_owner
            .get()
            .filter(|owner| owner.is_normal() && owner.owns(window))?;
        let index = {
            let model = self.model.try_borrow().ok()?;
            if model.switcher_view().is_some() {
                return None;
            }
            let model = model.view(u32::MAX);
            if close && model.active != Some(id) {
                return None;
            }
            model.visible_tabs.iter().position(|tab| tab.id() == id)?
        };
        // Preserve the stock retry-after-cancel close path for the same
        // active tab, but never activate a tab whose close is unresolved.
        let pending = self.tab_closes.try_borrow().ok()?.get(&id).copied();
        if pending.is_some() && !(close && pending == Some(TabClose::Requested)) {
            return None;
        }
        let (view, ticket) = {
            let views = self.views.try_borrow().ok()?;
            let live = views.iter().find(|live| live.id == id)?;
            (live.view.clone(), live.ticket?)
        };
        let mut deck = window.view_for_id(CONTENT_DECK)?;
        let mut owner_view = View::from(window);
        if !self.browsers.try_borrow().ok()?.contains(&id)
            || view.is_valid() == 0
            || view.is_attached() == 0
            || view.window()?.is_same(Some(&mut owner_view)) == 0
            || view.parent_view()?.is_same(Some(&mut deck)) == 0
        {
            return None;
        }
        let mut browser = view.browser()?;
        let browser_id = browser.identifier();
        let mut native = View::from(&view);
        if browser.is_valid() == 0
            || !owner.has_browser(ticket, browser_id)
            || browser_view_get_for_browser(Some(&mut browser))?.is_same(Some(&mut native)) == 0
            || (close
                && (view.is_drawn() == 0
                    || window
                        .view_for_id(navigation::ACTIVE_VIEW_ID)?
                        .is_same(Some(&mut native))
                        == 0))
        {
            return None;
        }
        Some(RailCloseReceipt {
            browser_id,
            rail_epoch: self
                .vertical_rail
                .try_borrow()
                .ok()?
                .as_ref()?
                .owned_hit(window, id, index, hit, close)?,
            document_generation: self.link_generation.get(),
        })
    }

    pub(super) fn activate_rail_control(
        self: &Rc<Self>,
        window: &Window,
        id: TabId,
        hit: &Button,
        close: bool,
    ) {
        let Some(receipt) = self.rail_control_receipt(window, id, hit, close) else {
            return;
        };
        if !close {
            self.activate(window, id);
        } else if receipt.document_generation != u64::MAX && !self.rail_close_pending.replace(true)
        {
            // Removing this native row is never safe inside its own button callback.
            let mut task = CloseRailTab::new(Rc::downgrade(self), id, hit.clone(), receipt);
            if post_task(ThreadId::UI, Some(&mut task)) == 0 {
                self.rail_close_pending.set(false);
            }
        }
    }

    fn finish_rail_close(&self, id: TabId, hit: &Button, receipt: RailCloseReceipt) {
        if self.rail_close_pending.replace(false)
            && let Some(window) = hit.window()
            && self.rail_control_receipt(&window, id, hit, true) == Some(receipt)
        {
            self.request_tab_close(&window);
        }
    }

    fn rail_new_tab_owner(&self, window: &Window, hit: &Button) -> Option<(ToolbarReceipt, u64)> {
        if !self.can_open_tab()
            || !self.tab_closes.try_borrow().ok()?.is_empty()
            || self.menu().is_some_and(|menu| menu.is_open())
            || self.shelf().is_some_and(|shelf| shelf.is_open())
            || self.history().is_some_and(|panel| panel.is_open())
            || self.find_bar().is_some_and(|bar| bar.is_open())
        {
            return None;
        }
        if self.model.try_borrow().ok()?.switcher_view().is_some() {
            return None;
        }
        let (receipt, _) = self.toolbar_live(window)?;
        let generation = self.link_generation.get();
        (generation != u64::MAX
            && self
                .vertical_rail
                .try_borrow()
                .ok()?
                .as_ref()?
                .owns_new_tab(window, receipt.tab, hit))
        .then_some((receipt, generation))
    }

    pub(super) fn request_rail_new_tab(self: &Rc<Self>, window: &Window, hit: &Button) {
        let Some(receipt) = self.rail_new_tab_owner(window, hit) else {
            return;
        };
        if !self.rail_new_tab_pending.replace(true) {
            // Creating Start replaces native controls. Do not do this in the
            // original button callback, or accept a second press while queued.
            let mut task = OpenRailNewTab::new(Rc::downgrade(self), hit.clone(), receipt);
            if post_task(ThreadId::UI, Some(&mut task)) == 0 {
                self.rail_new_tab_pending.set(false);
            }
        }
    }

    fn finish_rail_new_tab(self: &Rc<Self>, hit: &Button, receipt: (ToolbarReceipt, u64)) {
        if self.rail_new_tab_pending.get()
            && let Some(window) = hit.window()
            && self.rail_new_tab_owner(&window, hit) == Some(receipt)
        {
            self.on_accelerator(&window, NEW_TAB);
        }
        self.rail_new_tab_pending.set(false);
    }

    pub(super) fn move_active_tab(
        &self,
        window: &Window,
        id: TabId,
        direction: TabMove,
    ) -> Option<()> {
        if self.destroyed.get()
            || window.is_closed() != 0
            || !self.tab_closes.borrow().is_empty()
            || self.menu().is_some_and(|menu| menu.is_open())
            || self.shelf().is_some_and(|shelf| shelf.is_open())
        {
            return None;
        }
        let (from, to, neighbor_id, total) = {
            let model = self.model.borrow();
            let ordered = model.view(u32::MAX);
            if ordered.active != Some(id) || model.switcher_view().is_some() {
                return None;
            }
            let (from, to) = model.active_move_positions(direction)?;
            (
                from,
                to,
                ordered.visible_tabs.get(to)?.id(),
                ordered.tab_count,
            )
        };
        {
            let browsers = self.browsers.borrow();
            if browsers.len() != total
                || !browsers.contains(&id)
                || !browsers.contains(&neighbor_id)
            {
                return None;
            }
        }
        let strip = window.view_for_id(TAB_STRIP)?.as_panel()?;
        if strip.child_view_count() != total + FIXED_STRIP_CONTROLS {
            return None;
        }
        let (mut active, mut neighbor) = {
            let views = self.views.borrow();
            if views.len() != total {
                return None;
            }
            let active = views.iter().find(|view| view.id == id)?;
            let neighbor = views.iter().find(|view| view.id == neighbor_id)?;
            (View::from(&active.button), View::from(&neighbor.button))
        };
        let from_child = i32::try_from(from + FIXED_STRIP_CONTROLS).ok()?;
        let to_child = i32::try_from(to + FIXED_STRIP_CONTROLS).ok()?;
        if !chip_at(&strip, from_child, &mut active) || !chip_at(&strip, to_child, &mut neighbor) {
            return None;
        }

        // Reorder an existing LabelButton, not a BrowserView. Verify both
        // child identities before publishing a different logical order.
        strip.reorder_child_view(Some(&mut active), to_child);
        if !chip_at(&strip, to_child, &mut active) || !chip_at(&strip, from_child, &mut neighbor) {
            strip.reorder_child_view(Some(&mut active), from_child);
            return None;
        }
        let moved = {
            let mut model = self.model.borrow_mut();
            model.view(u32::MAX).active == Some(id)
                && model.active_move_positions(direction) == Some((from, to))
                && model.move_active_tab(direction)
        };
        if !moved {
            strip.reorder_child_view(Some(&mut active), from_child);
            return None;
        }

        // Do not call present(): the active browser, navigation and focus
        // are unchanged. Only the native strip and picker projection move.
        self.update_labels(window);
        window.layout();
        Some(())
    }

    pub(super) fn cycle_from_toolbar(&self, window: &Window, direction: Cycle) -> bool {
        let Some((receipt, _)) = self.toolbar_live(window) else {
            return false;
        };
        let deck_ready = self
            .model
            .try_borrow()
            .is_ok_and(|model| model.switcher_view().is_none())
            && self
                .tab_closes
                .try_borrow()
                .is_ok_and(|closes| closes.is_empty());
        if !deck_ready
            || self.menu().is_some_and(|menu| menu.is_open())
            || self.shelf().is_some_and(|shelf| shelf.is_open())
            || self.history().is_some_and(|panel| panel.is_open())
            || self.find_bar().is_some_and(|bar| bar.is_open())
        {
            return false;
        }
        self.select_tab(window, receipt.tab, TabSelection::Relative(direction));
        true
    }

    pub(super) fn select_tab(&self, window: &Window, source: TabId, selection: TabSelection) {
        if self.destroyed.get()
            || window.is_closed() != 0
            || window.is_active() == 0
            || self.menu().is_some_and(|menu| menu.is_open())
            || self.shelf().is_some_and(|shelf| shelf.is_open())
        {
            return;
        }
        let target = {
            let model = self.model.borrow();
            let strip = model.view(u32::MAX);
            if strip.active != Some(source) || model.switcher_view().is_some() {
                return;
            }
            select_from_order(strip.visible_tabs, strip.active, selection)
        };
        let Some(target) = target.filter(|target| *target != source) else {
            return;
        };
        let closing = {
            let closes = self.tab_closes.borrow();
            closes.contains_key(&source) || closes.contains_key(&target)
        };
        if closing {
            return;
        }
        let target_view = self
            .views
            .borrow()
            .iter()
            .find(|tab| tab.id == target)
            .map(|tab| tab.view.clone());
        let Some(target_view) = target_view.filter(|view| {
            view.browser()
                .is_some_and(|browser| browser.is_valid() != 0)
        }) else {
            return;
        };
        let no_close_pending = self.tab_closes.borrow().is_empty();
        let immediate = if no_close_pending
            && !self.history().is_some_and(|panel| panel.is_open())
            && !self.find_bar().is_some_and(|bar| bar.is_open())
        {
            CycleFocus::prepare(window, &target_view)
        } else {
            None
        };
        self.activate_with_focus(window, target, immediate);
    }

    fn activate(&self, window: &Window, id: TabId) {
        self.activate_with_focus(window, id, None);
    }

    fn activate_with_focus(&self, window: &Window, id: TabId, immediate: Option<CycleFocus>) {
        if self.destroyed.get() {
            return;
        }
        self.dismiss_toolbar_panels(window);
        self.dismiss_menu(window);
        self.dismiss_shelf(window);
        let was_active = self.is_active(id);
        let activated = self.model.borrow_mut().activate_tab(id);
        if activated {
            if !was_active {
                self.dismiss_find(window);
            }
            if let Some(immediate) = immediate {
                let page_request =
                    self.model.borrow_mut().take_focus_request() == Some(FocusRequest::Page(id));
                self.present(window, false);
                let safe_target = self.is_active(id) && !self.tab_closes.borrow().contains_key(&id);
                if page_request && safe_target {
                    let _ = immediate.request(window);
                }
            } else {
                self.present(window, true);
            }
        }
    }

    pub(super) fn toggle_switcher(&self, window: &Window) {
        if self.destroyed.get() {
            return;
        }
        self.dismiss_toolbar_panels(window);
        self.dismiss_focus_timer(window);
        self.dismiss_history(false);
        self.dismiss_menu(window);
        self.dismiss_shelf(window);
        let Some(picker) = self.picker.borrow().clone() else {
            return;
        };
        if self.model.borrow().switcher_view().is_some() {
            self.switcher_key(window, SwitcherKey::Cancel);
            return;
        }
        self.dismiss_find(window);
        self.model.borrow_mut().open_switcher();
        picker.reset_query();
        self.render_switcher(window);
        let focus = self.model.borrow_mut().take_focus_request();
        if focus == Some(FocusRequest::SwitcherSearch) {
            picker.focus_search();
        }
    }

    pub(super) fn work_picker(&self) -> Option<Rc<tab_switcher::WorkPicker>> {
        Some(self.picker.try_borrow().ok()?.as_ref()?.work())
    }

    pub(super) fn work_picker_context(&self, window: &Window) -> Option<tab_switcher::WorkContext> {
        if currently_on(ThreadId::UI) == 0
            || window.is_valid() == 0
            || window.client_area_bounds_in_screen().width < tab_switcher::WORK_MIN_WIDTH
            || !self.tab_closes.try_borrow().ok()?.is_empty()
        {
            return None;
        }
        let (owner, active_browser) = self.normal_window_request_source(window)?;
        if !owner.is_normal() || !owner.owns(window) {
            return None;
        }
        let picker = self.picker.try_borrow().ok()?.as_ref()?.clone();
        if picker.recent_mode()
            || self.menu().is_some_and(|menu| menu.is_open())
            || self.shelf().is_some_and(|shelf| shelf.is_open())
            || self.history().is_some_and(|panel| panel.is_open())
            || self.find_bar().is_some_and(|bar| bar.is_open())
        {
            return None;
        }
        let (active, ids) = {
            let model = self.model.try_borrow().ok()?;
            model.switcher_view()?;
            let chrome = model.view(u32::MAX);
            let ids: Vec<_> = chrome.visible_tabs.iter().map(Tab::id).collect();
            if ids.is_empty() || ids.len() > MAX_TABS || ids.len() != chrome.tab_count {
                return None;
            }
            (chrome.active?, ids)
        };
        let candidates = {
            let registered = self.browsers.try_borrow().ok()?;
            let live = self.views.try_borrow().ok()?;
            if ids.len() != registered.len() || ids.len() != live.len() {
                return None;
            }
            ids.iter()
                .map(|id| {
                    if !registered.contains(id) {
                        return None;
                    }
                    Some((*id, live.iter().find(|item| item.id == *id)?.view.clone()))
                })
                .collect::<Option<Vec<_>>>()?
        };
        let mut deck = window.view_for_id(CONTENT_DECK)?;
        if deck.as_panel()?.child_view_count() != ids.len() {
            return None;
        }
        let mut window_view = View::from(window);
        let mut observed = Vec::with_capacity(ids.len());
        for (id, view) in candidates {
            if view.is_valid() == 0
                || view.is_attached() == 0
                || view.window()?.is_same(Some(&mut window_view)) == 0
                || view.parent_view()?.is_same(Some(&mut deck)) == 0
            {
                return None;
            }
            let mut browser = view.browser()?;
            let browser_id = browser.identifier();
            if browser.is_valid() == 0
                || browser_id <= 0
                || browser_view_get_for_browser(Some(&mut browser))?
                    .is_same(Some(&mut View::from(&view)))
                    == 0
                || (id == active && browser_id != active_browser)
                || observed.iter().any(|(_, prior)| *prior == browser_id)
            {
                return None;
            }
            observed.push((id, browser_id));
        }
        let document_generation = self.link_generation.get();
        if document_generation == 0 || document_generation == u64::MAX {
            return None;
        }
        Some(tab_switcher::WorkContext {
            owner: std::num::NonZeroU64::new(u64::try_from(window.id()).ok()?)?,
            active,
            document_generation,
            mounted: observed,
        })
    }

    pub(super) fn work_picker_titles(&self) -> Vec<(TabId, String)> {
        self.model.try_borrow().map_or_else(
            |_| Vec::new(),
            |model| {
                model
                    .view(u32::MAX)
                    .visible_tabs
                    .iter()
                    .map(|tab| (tab.id(), tab.title().to_owned()))
                    .collect()
            },
        )
    }

    pub(super) fn work_picker_appearance(&self) -> ChromeAppearance {
        self.appearance.get()
    }

    pub(super) fn apply_work_picker_outcome(
        &self,
        window: &Window,
        outcome: tab_switcher::WorkOutcome,
    ) {
        if !matches!(outcome, tab_switcher::WorkOutcome::NoChange)
            && !self
                .normal_window_request_source(window)
                .is_some_and(|(owner, _)| owner.is_normal() && owner.owns(window))
        {
            return;
        }
        match outcome {
            tab_switcher::WorkOutcome::NoChange => {}
            tab_switcher::WorkOutcome::Activate(id) => self.activate(window, id),
            tab_switcher::WorkOutcome::Refresh { focus_stock_search } => {
                self.render_switcher(window);
                if let Some(picker) = self.picker.try_borrow().ok().and_then(|slot| slot.clone()) {
                    if focus_stock_search {
                        picker.focus_search();
                    } else {
                        picker.work().focus_back();
                    }
                }
            }
        }
    }

    pub(super) fn dismiss_work_picker(&self, window: &Window) {
        if !self
            .window_owner
            .get()
            .is_some_and(|owner| owner.is_normal() && owner.owns(window))
        {
            return;
        }
        if self.work_picker().is_some_and(|work| work.revoke()) {
            // Existing chord/address/deactivation paths retain their own focus.
            self.dismiss_switcher(window);
        }
    }

    fn retire_work_tab(&self, id: TabId) {
        if let Some(work) = self.work_picker() {
            work.forget_closed(id);
        }
    }

    pub(super) fn update_switcher_query(&self, window: &Window, query: &str) {
        if self.work_picker().is_some_and(|work| work.shown()) {
            return;
        }
        let changed = {
            let mut model = self.model.borrow_mut();
            model
                .switcher_view()
                .is_some_and(|view| view.query != query)
                && model.set_switcher_query(query)
        };
        if changed {
            self.render_switcher(window);
        }
    }

    /// Reserve this exact key only in the owned normal Search field. A
    /// rejected row or changed page can never fall through to active mute.
    pub(super) fn live_search_audio_key(
        &self,
        window: &Window,
        field: &Textfield,
        action: AudioKey,
    ) -> bool {
        let Some(picker) = self.picker.try_borrow().ok().and_then(|slot| slot.clone()) else {
            return false;
        };
        if !picker.owns_live_search_input(window, field) {
            return false;
        }
        if action == AudioKey::Toggle {
            let _ = self.toggle_highlighted_audio(window, field, &picker);
        }
        true
    }

    fn toggle_highlighted_audio(
        &self,
        window: &Window,
        field: &Textfield,
        picker: &Picker,
    ) -> Option<()> {
        let (owner, source_id) = self.normal_window_request_source(window)?;
        if !owner.is_normal() || !owner.owns(window) {
            return None;
        }
        let selection = || {
            let model = self.model.try_borrow().ok()?;
            let active = model.view(u32::MAX).active?;
            let live = model.switcher_view()?;
            let target = live.selection?;
            (target != active && live.results.iter().any(|tab| tab.id() == target))
                .then_some((active, target))
        };
        let (active, target) = selection()?;
        if !picker.owns_live_search(window, field)
            || !picker.highlighted_audio_row_is_drawn(window, target)
        {
            return None;
        }
        let generation = self.link_generation.get();
        if generation == 0 || generation == u64::MAX {
            return None;
        }

        let mut source = self.search_audio_page(window, owner, active, true)?;
        let mut selected = self.search_audio_page(window, owner, target, false)?;
        let current_source = self.search_audio_page(window, owner, active, true)?;
        let current_target = self.search_audio_page(window, owner, target, false)?;
        if current_source.stamp != source.stamp
            || current_source.stamp.browser_id != source_id
            || current_target.stamp != selected.stamp
            || current_source.browser.is_same(Some(&mut source.browser)) == 0
            || current_target.browser.is_same(Some(&mut selected.browser)) == 0
            || self.link_generation.get() != generation
            || self.normal_window_request_source(window)?.1 != source_id
            || !picker.owns_live_search(window, field)
            || !picker.highlighted_audio_row_is_drawn(window, target)
            || selection() != Some((active, target))
            || self.link_generation.get() != generation
        {
            return None;
        }
        // After the native geometry calls, compare the exact still-registered
        // receipts (without taking new addresses or consulting a different tab).
        {
            let views = self.views.try_borrow().ok()?;
            let browsers = self.browsers.try_borrow().ok()?;
            if !self.tab_closes.try_borrow().ok()?.is_empty()
                || [&current_source, &current_target].into_iter().any(|page| {
                    !browsers.contains(&page.stamp.tab)
                        || !views.iter().any(|live| {
                            live.id == page.stamp.tab
                                && live.ticket == Some(page.stamp.ticket)
                                && live.site_receipt.same_bookmark_stamp(&page.receipt)
                        })
                })
            {
                return None;
            }
        }
        if tab_audio::toggle_reviewed_host(&current_target.host, current_target.stamp.muted) {
            self.refresh_tab_audio(window);
        }
        Some(())
    }

    fn search_audio_page(
        &self,
        window: &Window,
        owner: &WindowOwner,
        tab: TabId,
        active: bool,
    ) -> Option<SearchAudioPage> {
        if !self.browsers.try_borrow().ok()?.contains(&tab)
            || !self.tab_closes.try_borrow().ok()?.is_empty()
        {
            return None;
        }
        let (view, ticket, receipt) = {
            let views = self.views.try_borrow().ok()?;
            let live = views.iter().find(|live| live.id == tab)?;
            (live.view.clone(), live.ticket?, live.site_receipt.clone())
        };

        let mut owner_view = View::from(window);
        let mut deck = window.view_for_id(CONTENT_DECK)?;
        if view.is_valid() == 0
            || view.is_attached() == 0
            || view.window()?.is_same(Some(&mut owner_view)) == 0
            || view.parent_view()?.is_same(Some(&mut deck)) == 0
            || (view.is_visible() != 0) != active
        {
            return None;
        }
        let mut browser = view.browser()?;
        let browser_id = browser.identifier();
        let mut actual_view = View::from(&view);
        if browser.is_valid() == 0
            || !owner.has_browser(ticket, browser_id)
            || browser_view_get_for_browser(Some(&mut browser))?.is_same(Some(&mut actual_view))
                == 0
        {
            return None;
        }
        let matched_active = window
            .view_for_id(navigation::ACTIVE_VIEW_ID)?
            .is_same(Some(&mut actual_view))
            != 0;
        if matched_active != active {
            return None;
        }
        let host = browser.host()?;
        let mut host_browser = host.browser()?;
        if host_browser.is_valid() == 0 || browser.is_same(Some(&mut host_browser)) == 0 {
            return None;
        }
        // Reuse the existing exact successful main-frame/visible-entry lease
        // on this particular browser. No address or host name escapes it.
        let document = receipt.with_bulk_address(&browser, |revision, _| Some(revision))?;
        let muted = host.is_audio_muted() != 0;
        let views = self.views.try_borrow().ok()?;
        let live = views.iter().find(|live| live.id == tab)?;
        if live.ticket != Some(ticket) || !live.site_receipt.same_bookmark_stamp(&receipt) {
            return None;
        }
        Some(SearchAudioPage {
            stamp: SearchAudioStamp {
                tab,
                ticket,
                browser_id,
                document,
                muted,
            },
            receipt,
            browser,
            host,
        })
    }

    pub(super) fn jump_live_search_endpoint(
        &self,
        window: &Window,
        field: &Textfield,
        key: SwitcherKey,
    ) -> bool {
        let endpoint = |model: &Chrome| {
            let view = model.switcher_view()?;
            match key {
                SwitcherKey::First => view.results.first(),
                SwitcherKey::Last => view.results.last(),
                _ => None,
            }
            .map(|tab| tab.id())
        };
        let Some((owner, browser)) = self.normal_window_request_source(window) else {
            return false;
        };
        if !owner.is_normal() || !owner.owns(window) {
            return false;
        }
        let Some(picker) = self
            .picker
            .try_borrow()
            .ok()
            .and_then(|picker| picker.clone())
        else {
            return false;
        };
        let Some(target) = self
            .model
            .try_borrow()
            .ok()
            .and_then(|model| endpoint(&model))
        else {
            return false;
        };
        if !picker.owns_live_search(window, field)
            || !picker.live_endpoint_is_drawn(window, target)
            || !self
                .normal_window_request_source(window)
                .is_some_and(|(_, id)| id == browser)
            || !picker.owns_live_search(window, field)
            || !self
                .browsers
                .try_borrow()
                .is_ok_and(|live| live.contains(&target))
            || !self
                .tab_closes
                .try_borrow()
                .is_ok_and(|closing| closing.is_empty())
        {
            return false;
        }
        let handled = self
            .model
            .try_borrow_mut()
            .is_ok_and(|mut model| endpoint(&model) == Some(target) && model.switcher_key(key));
        if handled {
            // Selection only: keep Search focus and do not present a browser.
            self.render_switcher(window);
        }
        handled
    }

    pub(super) fn switcher_key(&self, window: &Window, key: SwitcherKey) -> bool {
        if !matches!(
            key,
            SwitcherKey::Previous | SwitcherKey::Next | SwitcherKey::Confirm | SwitcherKey::Cancel
        ) {
            return false;
        }
        if key != SwitcherKey::Cancel && self.work_picker().is_some_and(|work| work.shown()) {
            return false;
        }
        let handled = {
            let mut model = self.model.borrow_mut();
            if model.switcher_view().is_none() {
                return false;
            }
            model.switcher_key(key)
        };
        if handled {
            if matches!(key, SwitcherKey::Confirm | SwitcherKey::Cancel) {
                self.present(window, true);
            } else {
                self.render_switcher(window);
            }
        }
        // Absorb picker keys even with no matches, without navigating the page.
        true
    }

    pub(super) fn choose_switcher_result(&self, window: &Window, id: TabId) {
        if self.work_picker().is_some_and(|work| work.shown()) {
            return;
        }
        let valid = self
            .model
            .borrow()
            .switcher_view()
            .is_some_and(|view| view.results.iter().any(|tab| tab.id() == id));
        if valid {
            self.activate(window, id);
        }
    }

    pub(super) fn new_tab_from_live_picker(self: &Rc<Self>, window: &Window, button: &Button) {
        if !self.can_open_tab()
            || !self
                .normal_window_request_source(window)
                .is_some_and(|(owner, _)| owner.is_normal() && owner.owns(window))
            || self
                .tab_closes
                .try_borrow()
                .map_or(true, |closes| !closes.is_empty())
        {
            return;
        }
        let live = self
            .model
            .try_borrow()
            .is_ok_and(|model| model.switcher_view().is_some());
        let picker = self
            .picker
            .try_borrow()
            .ok()
            .and_then(|picker| picker.clone());
        if live && picker.is_some_and(|picker| picker.owns_live_new_tab(window, button)) {
            self.on_accelerator(window, NEW_TAB);
        }
    }

    pub(super) fn prepare_pin_picker_target(
        &self,
        window: &Window,
        context: &tab_switcher::WorkContext,
    ) -> Option<PinPickerTarget> {
        let size = window.client_area_bounds_in_screen();
        if size.width < concept_titlebar::MIN_WIDTH || size.height < 300 {
            return None;
        }
        let model = self.model.try_borrow().ok()?;
        let strip = model.view(u32::MAX);
        if strip.active != Some(context.active) {
            return None;
        }
        let current = strip
            .visible_tabs
            .iter()
            .find(|tab| tab.id() == context.active)?;
        let pin = !current.is_pinned();
        Some(PinPickerTarget {
            context: context.clone(),
            size: (size.width, size.height),
            plan: model.plan_active_pin(context.owner, pin).ok()??,
            pin,
        })
    }

    pub(super) fn pin_picker_target_current(
        &self,
        window: &Window,
        context: &tab_switcher::WorkContext,
        target: &PinPickerTarget,
    ) -> bool {
        target.same_client_size(window)
            && *context == target.context
            && self.model.try_borrow().is_ok_and(|model| {
                model
                    .planned_active_pin_order(context.owner, &target.plan)
                    .is_some()
            })
    }

    pub(super) fn pin_from_live_picker(&self, window: &Window, button: &Button) {
        let Some(picker) = self
            .picker
            .try_borrow()
            .ok()
            .and_then(|picker| picker.clone())
        else {
            return;
        };
        let Some(target) = picker.take_pin_target(window, button) else {
            return;
        };
        if self
            .commit_picker_pin(window, button, &picker, &target)
            .is_none()
        {
            self.render_switcher(window);
            return;
        }

        // End this picker session instead of making the same press an Unpin.
        // Do not use present/activate: the mounted page and its state stay put.
        self.dismiss_switcher(window);
        self.update_labels(window);
        if self.normal_window_request_source(window).is_some() {
            picker.focus_summary();
        }
    }

    fn commit_picker_pin(
        &self,
        window: &Window,
        button: &Button,
        picker: &Picker,
        target: &PinPickerTarget,
    ) -> Option<()> {
        let before = self.work_picker_context(window)?;
        let owner = self.window_owner.get()?;
        let (_, active_browser) = before.mounted.iter().find(|(id, _)| *id == before.active)?;
        let ticket = self
            .views
            .try_borrow()
            .ok()?
            .iter()
            .find(|item| item.id == before.active)?
            .ticket?;
        if !owner.has_browser(ticket, *active_browser)
            || !self.pin_picker_target_current(window, &before, target)
        {
            return None;
        }
        let after = {
            let model = self.model.try_borrow().ok()?;
            model
                .planned_active_pin_order(before.owner, &target.plan)?
                .iter()
                .map(|tab| tab.id)
                .collect::<Vec<_>>()
        };
        let strip = window.view_for_id(TAB_STRIP)?.as_panel()?;
        let count = before.mounted.len();
        if count == 0
            || count > MAX_TABS
            || count != after.len()
            || strip.child_view_count() != count + FIXED_STRIP_CONTROLS
        {
            return None;
        }
        let mut chips = {
            let views = self.views.try_borrow().ok()?;
            before
                .mounted
                .iter()
                .map(|(id, _)| {
                    let chip = views.iter().find(|entry| entry.id == *id)?;
                    Some((*id, View::from(&chip.button)))
                })
                .collect::<Option<Vec<_>>>()?
        };
        let from = before
            .mounted
            .iter()
            .position(|(id, _)| *id == before.active)?;
        let to = after.iter().position(|id| *id == before.active)?;
        let child_index = |index| (index + FIXED_STRIP_CONTROLS) as i32;
        for (index, (_, chip)) in chips.iter_mut().enumerate() {
            if !chip_at(&strip, child_index(index), chip) {
                return None;
            }
        }
        if from != to {
            strip.reorder_child_view(Some(&mut chips[from].1), child_index(to));
        }
        let committed = after.iter().enumerate().all(|(index, id)| {
            chips
                .iter_mut()
                .find(|(old, _)| old == id)
                .is_some_and(|(_, chip)| chip_at(&strip, child_index(index), chip))
        }) && picker.owns_pin_button(window, button)
            && owner.has_browser(ticket, *active_browser)
            && self
                .work_picker_context(window)
                .is_some_and(|fresh| self.pin_picker_target_current(window, &fresh, target))
            && self
                .model
                .try_borrow_mut()
                .is_ok_and(|mut model| model.commit_active_pin(before.owner, &target.plan));
        if !committed {
            if from != to
                && strip.is_valid() != 0
                && chip_at(&strip, child_index(to), &mut chips[from].1)
            {
                strip.reorder_child_view(Some(&mut chips[from].1), child_index(from));
            }
            return None;
        }
        Some(())
    }

    pub(super) fn recent_menu_browser(&self, window: &Window) -> Option<i32> {
        let (owner, browser_id) = self.normal_window_request_source(window)?;
        if !owner.is_normal()
            || !owner.owns(window)
            || !self.tab_closes.try_borrow().ok()?.is_empty()
            || self.model.try_borrow().ok()?.switcher_view().is_some()
            || self.history().is_some_and(|panel| panel.is_open())
            || self.find_bar().is_some_and(|bar| bar.is_open())
            || self.shelf().is_some_and(|shelf| shelf.is_open())
        {
            return None;
        }
        Some(browser_id)
    }

    pub(super) fn open_recent_from_menu(&self, window: &Window, button: &Button) {
        let Some(menu) = self.menu() else { return };
        let Some(browser_id) = menu.owned_recent_button(window, button) else {
            return;
        };
        let Some(picker) = self.picker.borrow().clone() else {
            return;
        };
        if self.recent_menu_browser(window) != Some(browser_id)
            || !menu.close(window, false)
            || self.recent_menu_browser(window) != Some(browser_id)
        {
            return;
        }

        // Prepare the existing picker before paint. Do not select or reopen
        // any row, and do not briefly expose the live-tab query or its focus.
        self.model.borrow_mut().open_switcher();
        picker.reset_query();
        picker.set_recent(Some(self.closed_pages.borrow().newest_first()));
        let _ = self.model.borrow_mut().take_focus_request();
        self.render_switcher(window);
        picker.focus_mode();
    }

    pub(super) fn toggle_recent_picker(&self, window: &Window) {
        if self.destroyed.get()
            || self.model.borrow().switcher_view().is_none()
            || self.work_picker().is_some_and(|work| work.shown())
        {
            return;
        }
        let picker = self.picker.borrow().clone();
        let Some(picker) = picker else { return };
        if picker.recent_mode() {
            picker.set_recent(None);
            self.render_switcher(window);
            picker.focus_search();
        } else {
            let entries = self.closed_pages.borrow().newest_first();
            picker.set_recent(Some(entries));
            self.render_switcher(window);
            picker.focus_mode();
        }
    }

    pub(super) fn recent_clear_source(&self, window: &Window) -> Option<(ToolbarReceipt, u64)> {
        if !self.tab_closes.try_borrow().ok()?.is_empty()
            || self.model.try_borrow().ok()?.switcher_view().is_none()
            || !self.picker.try_borrow().ok()?.as_ref()?.recent_mode()
        {
            return None;
        }
        let (receipt, _) = self.toolbar_live(window)?;
        let generation = self.link_generation.get();
        (generation != u64::MAX).then_some((receipt, generation))
    }

    pub(super) fn finish_recent_clear(
        &self,
        window: &Window,
        source: &Button,
        token: &Rc<()>,
        expected: (ToolbarReceipt, u64),
    ) {
        if self.recent_clear_source(window) != Some(expected) {
            return;
        }
        let Some(picker) = self.picker.try_borrow().ok().and_then(|slot| slot.clone()) else {
            return;
        };
        if picker
            .recent_clear_rows(window, source, token, expected)
            .is_none()
        {
            return;
        }
        // A held key must not land on Confirm when the Review button retires.
        // A focus callback can reenter Views, so validate again before mutation.
        picker.focus_mode();
        if self.recent_clear_source(window) != Some(expected) {
            return;
        }
        let Some((confirm, rows)) = picker.recent_clear_rows(window, source, token, expected)
        else {
            return;
        };
        let replacement = {
            let mut stack = self.closed_pages.borrow_mut();
            if confirm {
                let _ = stack.clear_reviewed(&rows);
                Some(stack.newest_first())
            } else if !stack.matches_review(&rows) {
                Some(stack.newest_first())
            } else {
                None
            }
        };
        if let Some(replacement) = replacement {
            picker.set_recent(Some(replacement));
        } else {
            picker.review_recent_clear(expected);
        }
        self.render_switcher(window);
    }

    pub(super) fn revoke_recent_clear_review(&self, window: &Window) {
        if self.destroyed.get()
            || !self
                .window_owner
                .get()
                .is_some_and(|owner| owner.is_normal() && owner.owns(window))
        {
            return;
        }
        if let Some(picker) = self.picker.try_borrow().ok().and_then(|slot| slot.clone()) {
            picker.revoke_recent_clear(window, self.appearance.get(), self.can_open_tab());
        }
    }

    pub(super) fn choose_recent_result(self: &Rc<Self>, window: &Window, entry: &ReopenEntry) {
        if self.model.borrow().switcher_view().is_some()
            && self
                .picker
                .borrow()
                .as_ref()
                .is_some_and(Picker::recent_mode)
        {
            self.reopen_entry(window, entry);
        }
    }

    pub(super) fn dismiss_recent_picker(&self, window: &Window) {
        let recent = self
            .picker
            .borrow()
            .as_ref()
            .is_some_and(Picker::recent_mode);
        if recent {
            self.dismiss_switcher(window);
        }
    }

    fn dismiss_switcher(&self, window: &Window) {
        let closed = {
            let mut model = self.model.borrow_mut();
            let closed = model.switcher_key(SwitcherKey::Cancel);
            if closed {
                let _ = model.take_focus_request();
            }
            closed
        };
        if closed {
            self.render_switcher(window);
        }
    }

    pub(super) fn refresh_tab_audio(&self, window: &Window) {
        if !self.destroyed.get() {
            self.render_switcher(window);
        }
    }

    /// Observe the engine flag only for results in this live normal picker.
    /// No audio state survives this paint and no native calls borrow the model.
    fn picker_muted_rows(&self, window: &Window) -> Option<Vec<TabId>> {
        let candidates = {
            let model = self.model.try_borrow().ok()?;
            let results = model.switcher_view()?.results;
            let views = self.views.try_borrow().ok()?;
            let browsers = self.browsers.try_borrow().ok()?;
            let closing = self.tab_closes.try_borrow().ok()?;
            results
                .into_iter()
                .take(MAX_TABS)
                .filter_map(|tab| {
                    let id = tab.id();
                    if closing.contains_key(&id) || !browsers.contains(&id) {
                        return None;
                    }
                    let view = views.iter().find(|entry| entry.id == id)?.view.clone();
                    Some((id, view))
                })
                .collect::<Vec<_>>()
        };
        if candidates.is_empty() {
            return Some(Vec::new());
        }
        if !self
            .normal_window_request_source(window)
            .is_some_and(|(owner, _)| owner.is_normal() && owner.owns(window))
        {
            return None;
        }
        let mut owner_view = View::from(window);
        let mut deck = window.view_for_id(CONTENT_DECK)?;
        let muted = candidates
            .into_iter()
            .filter_map(|(id, view)| {
                if view.is_valid() == 0
                    || view.is_attached() == 0
                    || view.window()?.is_same(Some(&mut owner_view)) == 0
                    || view.parent_view()?.is_same(Some(&mut deck)) == 0
                {
                    return None;
                }
                let mut browser = view.browser()?;
                let mut actual_view = View::from(&view);
                if browser.is_valid() == 0
                    || browser_view_get_for_browser(Some(&mut browser))?
                        .is_same(Some(&mut actual_view))
                        == 0
                {
                    return None;
                }
                (super::tab_audio::read(&browser) == Some(true)).then_some(id)
            })
            .collect();
        Some(muted)
    }

    fn render_switcher(&self, window: &Window) {
        let picker = self.picker.borrow().clone();
        if let Some(picker) = picker {
            let sound_muted = window
                .view_for_id(navigation::ACTIVE_VIEW_ID)
                .and_then(|view| view.as_browser_view())
                .and_then(|view| view.browser())
                .as_ref()
                .and_then(super::tab_audio::read);
            let normal_picker = self
                .window_owner
                .get()
                .is_some_and(|owner| owner.is_normal() && owner.owns(window));
            let muted_rows = if normal_picker && !picker.recent_mode() {
                self.picker_muted_rows(window).unwrap_or_default()
            } else {
                Vec::new()
            };
            let projection = tab_switcher::project(&self.model.borrow(), sound_muted, &muted_rows);
            let work = self.work_picker_context(window);
            picker.render(
                window,
                &projection,
                self.appearance.get(),
                self.can_open_tab(),
                normal_picker,
                work.as_ref(),
            );
            picker.sync_pin(
                window,
                self,
                projection.expanded,
                work.as_ref(),
                self.appearance.get(),
            );
        }
        self.sync_rail_new_tab(window);
    }

    fn reopen_closed_page(self: &Rc<Self>, window: &Window) {
        let entry = self.closed_pages.borrow().peek();
        if let Some(entry) = entry {
            self.reopen_entry(window, &entry);
        }
    }

    fn reopen_entry(self: &Rc<Self>, window: &Window, entry: &ReopenEntry) {
        if !self.can_open_tab() || !self.closed_pages.borrow().contains(entry) {
            return;
        }
        let picker_open = self.model.borrow().switcher_view().is_some();
        let opened = self.open(window, entry.url()).is_some();
        self.closed_pages.borrow_mut().consume_opened(entry, opened);
        if !opened && picker_open {
            // BrowserView creation can fail after the provisional model tab
            // closes the switcher. Either way hide it and keep the entry.
            self.dismiss_switcher(window);
            self.render_switcher(window);
            if let Some(picker) = self.picker.borrow().as_ref() {
                picker.focus_summary();
            }
        }
    }

    fn request_tab_close(&self, window: &Window) {
        self.clear_attachment_notice(Some(window));
        self.dismiss_history(false);
        let Some(id) = self.model.borrow().view(u32::MAX).active else {
            return;
        };
        let (live_tabs, browser) = {
            let tabs = self.views.borrow();
            let browser = tabs
                .iter()
                .find(|tab| tab.id == id)
                .and_then(|tab| tab.view.browser());
            (tabs.len(), browser)
        };
        if live_tabs == 1 {
            // The last tab follows the usual window-close path, including
            // any beforeunload dialog and the existing CEF shutdown gate.
            window.close();
        } else if let Some(browser) = browser
            && let Some(host) = browser.host()
        {
            let previous = self.tab_closes.borrow().get(&id).copied();
            if previous != Some(TabClose::Ready) {
                self.tab_closes.borrow_mut().insert(id, TabClose::Requested);
                let armed = CloseOwner::new(id, browser.identifier()).filter(|owner| {
                    reopen_address(&browser)
                        .is_some_and(|url| self.closed_pages.borrow_mut().arm(*owner, &url))
                });
                // The existing native close permission flow is unchanged.
                // A later async DoClose cannot qualify this capture.
                host.close_browser(0);
                if let Some(owner) = armed {
                    self.closed_pages.borrow_mut().disarm(owner);
                }
            }
        }
    }

    /// An Alloy DoClose is the browser's permission to continue after
    /// beforeunload. Default handling would close the entire native window.
    pub(super) fn allow_tab_teardown(self: &Rc<Self>, id: TabId, browser: Option<i32>) -> bool {
        let previous = self.tab_closes.borrow().get(&id).copied();
        match previous {
            Some(TabClose::Ready) => true,
            Some(TabClose::Requested) => {
                self.tab_closes.borrow_mut().insert(id, TabClose::Ready);
                let mut task = FinishTabClose::new(Rc::downgrade(self), id);
                if post_task(ThreadId::UI, Some(&mut task)) != 0 {
                    if let Some(owner) = browser.and_then(|browser| CloseOwner::new(id, browser)) {
                        self.closed_pages.borrow_mut().note_ready(owner);
                    }
                    true
                } else {
                    // If the UI thread is shutting down, let CEF take its
                    // standard close path rather than leaving a partial close.
                    self.tab_closes.borrow_mut().remove(&id);
                    false
                }
            }
            None => false,
        }
    }

    fn finish_tab_close(&self, id: TabId) {
        if self.destroyed.get() || self.tab_closes.borrow().get(&id) != Some(&TabClose::Ready) {
            return;
        }
        let window = self
            .views
            .borrow()
            .iter()
            .find(|tab| tab.id == id)
            .and_then(|tab| tab.view.window());
        let Some(window) = window else { return };
        let strip = window
            .view_for_id(TAB_STRIP)
            .and_then(|view| view.as_panel());
        let deck = window
            .view_for_id(CONTENT_DECK)
            .and_then(|view| view.as_panel());
        let (Some(strip), Some(deck)) = (strip, deck) else {
            // An already dismantling native layout must finish via its host.
            window.close();
            return;
        };
        let tab = {
            let mut views = self.views.borrow_mut();
            let Some(index) = views.iter().position(|tab| tab.id == id) else {
                return;
            };
            views.remove(index)
        };
        if let Some(browser) = tab.view.browser()
            && let Some(owner) = CloseOwner::new(id, browser.identifier())
        {
            let eligible = self.closed_pages.borrow().needs_snapshot(owner);
            if eligible {
                let address = reopen_address(&browser);
                self.closed_pages
                    .borrow_mut()
                    .mark_detached(owner, address.as_deref());
            }
        }
        if self.is_active(id) {
            self.dismiss_find(&window);
        }
        let closed = self.model.borrow_mut().close_tab(id);
        if closed {
            self.retire_work_tab(id);
        }
        tab.view.set_id(0);
        tab.view.set_visible(0);
        strip.remove_child_view(Some(&mut View::from(&tab.button)));
        deck.remove_child_view(Some(&mut View::from(&tab.view)));
        self.present(&window, true);
        // Dropping the detached BrowserView releases its native host and CEF
        // then reports OnBeforeClose. Do not destroy it on the DoClose stack.
        drop(tab);
    }

    pub(super) fn is_active(&self, id: TabId) -> bool {
        self.model.borrow().view(u32::MAX).active == Some(id)
    }

    pub(super) fn history_owner(&self, window: &Window) -> Option<VerifiedOwner> {
        if self.destroyed.get() {
            return None;
        }
        let id = self.model.try_borrow().ok()?.view(u32::MAX).active?;
        if self.tab_closes.try_borrow().ok()?.contains_key(&id) {
            return None;
        }
        let views = self.views.try_borrow().ok()?;
        let owner = views.iter().find(|owner| owner.id == id)?;
        VerifiedOwner::read(
            window,
            id,
            &owner.view,
            self.link_generation.get(),
            &owner.site_receipt,
        )
    }

    #[cfg(test)]
    pub(super) fn split_fixture_deck(&self, window: &Window) -> Option<Panel> {
        if self.destroyed.get() || window.is_closed() != 0 {
            return None;
        }
        window.view_for_id(CONTENT_DECK)?.as_panel()
    }

    #[cfg(test)]
    pub(super) fn split_fixture_body_anchor(&self, window: &Window) -> Option<View> {
        let body = window.view_for_id(CONTENT_BODY)?;
        let mut parent = self.split_fixture_deck(window)?.parent_view()?;
        (body.is_same(Some(&mut parent)) != 0).then_some(body)
    }

    #[cfg(test)]
    pub(super) fn split_fixture_project_pointer_owner(
        &self,
        window: &Window,
        from: TabId,
        to: TabId,
    ) -> bool {
        let Some(members) = self.split_fixture_members(window) else {
            return false;
        };
        let [(left, first), (right, second)] = members.members;
        if members.active != from
            || left != from
            || right != to
            || first.id() != navigation::ACTIVE_VIEW_ID
            || second.id() != 0
        {
            return false;
        }
        {
            let mut model = self.model.borrow_mut();
            if !model.activate_tab(to) || model.take_focus_request() != Some(FocusRequest::Page(to))
            {
                return false;
            }
        }
        first.set_id(0);
        second.set_id(navigation::ACTIVE_VIEW_ID);
        self.update_labels(window);
        navigation::synchronize(window);
        true
    }

    #[cfg(test)]
    pub(super) fn split_fixture_members(
        &self,
        window: &Window,
    ) -> Option<super::split_geometry_fixture::DeckMembers> {
        let deck = self.split_fixture_deck(window)?;
        if !self.tab_closes.try_borrow().ok()?.is_empty()
            || self.browsers.try_borrow().ok()?.len() != 2
        {
            return None;
        }
        let active = self.model.try_borrow().ok()?.view(u32::MAX).active?;
        let views = self.views.try_borrow().ok()?;
        let [first, second] = views.as_slice() else {
            return None;
        };
        Some(super::split_geometry_fixture::DeckMembers {
            deck,
            active,
            members: [
                (first.id, first.view.clone()),
                (second.id, second.view.clone()),
            ],
        })
    }

    /// Sample the actual mounted deck in logical tab order from an explicit
    /// shelf action. Hidden background views need no focus or activation.
    fn bulk_session_candidates(&self, window: &Window, key: &WindowKey) -> Option<Vec<Candidate>> {
        if currently_on(ThreadId::UI) == 0
            || self.destroyed.get()
            || window.is_valid() == 0
            || window.is_closed() != 0
            || window.is_active() == 0
        {
            return None;
        }
        let deck = window.view_for_id(CONTENT_DECK)?.as_panel()?;
        let mut window_view = View::from(window);
        if deck.window()?.is_same(Some(&mut window_view)) == 0 {
            return None;
        }

        let model = self.model.try_borrow().ok()?;
        let strip = model.view(u32::MAX);
        let active = strip.active?;
        let ordered = strip.visible_tabs;
        let views = self.views.try_borrow().ok()?;
        let browsers = self.browsers.try_borrow().ok()?;
        let closing = self.tab_closes.try_borrow().ok()?;
        if ordered.is_empty()
            || ordered.len() > MAX_TABS
            || ordered.len() != strip.tab_count
            || ordered.len() != views.len()
            || ordered.len() != browsers.len()
            || ordered.len() != deck.child_view_count()
        {
            return None;
        }

        let mut seen = HashSet::with_capacity(ordered.len());
        let mut deck_view = View::from(&deck);
        let mut candidates = Vec::with_capacity(ordered.len());
        for tab in ordered {
            let id = tab.id();
            let entry = views.iter().find(|entry| entry.id == id)?;
            let view = &entry.view;
            if !browsers.contains(&id)
                || view.is_valid() == 0
                || view.is_attached() == 0
                || view.runtime_style() != RuntimeStyle::ALLOY
                || view.window()?.is_same(Some(&mut window_view)) == 0
                || view.parent_view()?.is_same(Some(&mut deck_view)) == 0
            {
                return None;
            }
            let mut native_view = View::from(view);
            if id == active
                && window
                    .view_for_id(navigation::ACTIVE_VIEW_ID)?
                    .is_same(Some(&mut native_view))
                    == 0
            {
                return None;
            }

            let mut browser = view.browser()?;
            let browser_id = browser.identifier();
            if browser.is_valid() == 0
                || browser_id <= 0
                || !seen.insert(browser_id)
                || browser_view_get_for_browser(Some(&mut browser))?.is_same(Some(&mut native_view))
                    == 0
            {
                return None;
            }
            if !closing.contains_key(&id)
                && let Some(candidate) = entry
                    .site_receipt
                    .with_bulk_address(&browser, |revision, address| {
                        Candidate::new(key, id, browser_id, revision, address)
                    })
            {
                candidates.push(candidate);
            }
        }
        Some(candidates)
    }

    fn capture_session_site(&self, window: &Window) -> Option<String> {
        if self.destroyed.get() || window.is_closed() != 0 {
            return None;
        }
        let active = self.model.borrow().view(u32::MAX).active?;
        if self.tab_closes.borrow().contains_key(&active) {
            return None;
        }
        let mut visible = window
            .view_for_id(navigation::ACTIVE_VIEW_ID)?
            .as_browser_view()?
            .browser()?;
        let owned = {
            let views = self.views.borrow();
            let entry = views.iter().find(|entry| entry.id == active)?;
            let owned = entry.view.browser()?;
            if owned.is_valid() == 0
                || visible.is_valid() == 0
                || owned.identifier() != visible.identifier()
                || owned.is_same(Some(&mut visible)) == 0
                || !entry.site_receipt.matches_current(&owned)
            {
                return None;
            }
            owned
        };
        reopen_address(&owned)
    }

    fn capture_session_page(&self, window: &Window) -> Option<link_shelf::PageUrlReceipt> {
        let owner = self.window_owner.get()?;
        if self.destroyed.get()
            || window.is_closed() != 0
            || !owner.is_normal()
            || !owner.owns(window)
        {
            return None;
        }
        let active = self.model.try_borrow().ok()?.view(u32::MAX).active?;
        if self.tab_closes.try_borrow().ok()?.contains_key(&active) {
            return None;
        }
        let (view, ticket, receipt) = {
            let views = self.views.try_borrow().ok()?;
            let live = views.iter().find(|live| live.id == active)?;
            (live.view.clone(), live.ticket?, live.site_receipt.clone())
        };
        let mut actual = window.view_for_id(navigation::ACTIVE_VIEW_ID)?;
        if view.is_drawn() == 0
            || view.is_same(Some(&mut actual)) == 0
            || !view
                .window()
                .is_some_and(|actual| actual.is_same(Some(&mut View::from(window))) != 0)
        {
            return None;
        }
        let browser = view.browser()?;
        if !owner.has_browser(ticket, browser.identifier()) {
            return None;
        }
        receipt.with_plain_page_address(&browser, |document, raw| {
            let views = self.views.try_borrow().ok()?;
            let live = views.iter().find(|live| live.id == active)?;
            if live.ticket != Some(ticket)
                || !live.site_receipt.same_bookmark_stamp(&receipt)
                || self.model.try_borrow().ok()?.view(u32::MAX).active != Some(active)
            {
                return None;
            }
            link_shelf::PageUrlReceipt::new(document, raw)
        })
    }

    pub(super) fn attachment_handler(self: &Rc<Self>, id: TabId) -> DownloadHandler {
        self.blocked_attachment.handler(Rc::downgrade(self), id)
    }

    pub(super) fn attachment_owner(&self, id: TabId) -> Option<(Browser, u64)> {
        if self.destroyed.get()
            || self.model.try_borrow().ok()?.view(u32::MAX).active != Some(id)
            || self.tab_closes.try_borrow().ok()?.contains_key(&id)
        {
            return None;
        }
        let native_view = self
            .views
            .try_borrow()
            .ok()?
            .iter()
            .find(|tab| tab.id == id)?
            .view
            .clone();
        Some((native_view.browser()?, self.link_generation.get()))
    }

    pub(super) fn refresh_attachment_notice(&self, window: &Window) {
        let Ok(model) = self.model.try_borrow() else {
            self.clear_attachment_notice(Some(window));
            return;
        };
        let active = model.view(u32::MAX).active;
        drop(model);
        let Ok(status) = self.page_status.try_borrow() else {
            self.clear_attachment_notice(Some(window));
            return;
        };
        let failed = status.visible();
        drop(status);
        self.blocked_attachment
            .render(window, active, self.link_generation.get(), failed);
    }

    pub(super) fn clear_attachment_notice(&self, window: Option<&Window>) {
        self.blocked_attachment.clear(window);
    }

    pub(super) fn observe_switcher_site(
        &self,
        id: TabId,
        browser: &mut Browser,
        event: SiteEvent<'_>,
    ) {
        if self.destroyed.get() || browser.is_valid() == 0 {
            return;
        }
        let owner = self
            .views
            .borrow()
            .iter()
            .find(|tab| tab.id == id)
            .and_then(|tab| tab.view.browser());
        if !owner.is_some_and(|mut owner| {
            owner.is_valid() != 0
                && owner.identifier() == browser.identifier()
                && browser.is_same(Some(&mut owner)) != 0
        }) {
            return;
        }
        if self.is_active(id) && !matches!(&event, SiteEvent::End(..)) {
            self.dismiss_history(false);
            let window = navigation::window_for_browser(Some(browser));
            self.clear_attachment_notice(window.as_ref());
            if let Some(window) = &window {
                self.clear_page_info_identity(window);
                self.revoke_open_page_copy(window);
                if let Some(menu) = self.menu() {
                    menu.discard_home_settings(window);
                }
                #[cfg(target_os = "linux")]
                self.dismiss_bookmark_create_review(window);
                self.dismiss_work_picker(window);
            }
        }
        let observation = event.read(browser);
        let change = {
            let mut views = self.views.borrow_mut();
            let Some(tab) = views.iter_mut().find(|tab| tab.id == id) else {
                return;
            };
            tab.site_receipt.observe(observation)
        };
        if self.is_active(id)
            && let Some(window) = navigation::window_for_browser(Some(browser))
        {
            self.sync_toolbar(&window);
        }
        let host = match &change {
            HostUpdate::Keep => return,
            HostUpdate::Clear => None,
            HostUpdate::Confirm(host) => Some(host.as_str()),
        };
        let changed = self.model.borrow_mut().set_site_host(id, host);
        let picker_open = changed && self.model.borrow().switcher_view().is_some();
        if picker_open && let Some(window) = navigation::window_for_browser(Some(browser)) {
            self.render_switcher(&window);
        }
    }

    pub(super) fn observe_page_status(
        &self,
        id: TabId,
        browser: Option<&mut Browser>,
        observe: impl FnOnce(&mut PageStatus, &Browser),
    ) {
        let Some(browser) = browser else { return };
        if self.destroyed.get() || self.status_tab.get() != Some(id) || !self.is_active(id) {
            return;
        }
        let owner = self
            .views
            .borrow()
            .iter()
            .find(|tab| tab.id == id)
            .and_then(|tab| tab.view.browser());
        if !owner.is_some_and(|owner| owner.identifier() == browser.identifier()) {
            return;
        }
        let visible = {
            let mut status = self.page_status.borrow_mut();
            observe(&mut status, browser);
            status.visible()
        };
        if let Some(window) = navigation::window_for_browser(Some(browser)) {
            page_status::show(&window, visible);
            self.refresh_attachment_notice(&window);
        }
    }

    pub(super) fn title_changed(&self, id: TabId, title: &str, window: Option<&Window>) {
        let title: String = title
            .chars()
            .filter(|ch| !ch.is_control())
            .take(120)
            .collect();
        let updated = self.model.borrow_mut().set_title(id, &title);
        if updated
            && let Some(window) = window
            && !self.destroyed.get()
        {
            self.update_labels(window);
        }
    }

    pub(super) fn browser_created(
        &self,
        id: TabId,
        ticket: Option<BrowserTicket>,
        browser: Option<&Browser>,
    ) {
        if let Some(ticket) = ticket {
            let Some(owner) = self.window_owner.get() else {
                window_lifetime_host::inconsistent("browser creation lost its window owner");
            };
            let Some(browser) = browser.filter(|browser| browser.is_valid() != 0) else {
                window_lifetime_host::inconsistent("browser creation omitted a valid browser");
            };
            let native_id = browser.identifier();
            if owner.has_browser(ticket, native_id) {
                return;
            }
            if !owner.confirm_browser(ticket, native_id) {
                window_lifetime_host::inconsistent("browser creation contradicted its reservation");
            }
        }
        self.browsers.borrow_mut().insert(id);
    }

    pub(super) fn acknowledge_browser_close(
        &self,
        ticket: BrowserTicket,
        browser_id: Option<i32>,
    ) -> bool {
        self.window_owner.get().is_some_and(|owner| {
            browser_id.is_some_and(|browser_id| owner.close_browser(ticket, browser_id))
        })
    }

    pub(super) fn browser_close_cleanup_complete(&self) {
        if let Some(owner) = self.window_owner.get() {
            owner.browser_close_cleanup_complete();
        }
    }

    pub(super) fn browser_closed(
        &self,
        id: TabId,
        browser: Option<i32>,
        window: Option<&Window>,
    ) -> bool {
        if let (Some(bar), Some(browser)) = (self.find_bar(), browser) {
            bar.browser_closed(browser, window);
        }
        if let Some(window) = window {
            self.dismiss_menu(window);
            self.dismiss_shelf(window);
        }
        let tab_teardown = self.tab_closes.borrow_mut().remove(&id) == Some(TabClose::Ready);
        {
            let mut recent = self.closed_pages.borrow_mut();
            if let Some(owner) = browser.and_then(|browser| CloseOwner::new(id, browser)) {
                recent.confirm_closed(owner, tab_teardown && !self.destroyed.get());
            }
            recent.forget_pending_tab(id);
        }
        self.browsers.borrow_mut().remove(&id);
        let closed = self.model.borrow_mut().close_tab(id);
        if closed {
            self.retire_work_tab(id);
        }
        let removed = {
            let mut views = self.views.borrow_mut();
            views
                .iter()
                .position(|tab| tab.id == id)
                .map(|index| views.remove(index))
        };
        drop(removed);
        let empty = self.browsers.borrow().is_empty() && self.views.borrow().is_empty();
        if !empty
            && !tab_teardown
            && !self.destroyed.get()
            && let Some(window) = window
        {
            self.present(window, false);
        }
        empty
    }

    pub(super) fn can_close_window(&self) -> bool {
        // A normal close already in progress supersedes any posted shortcut
        // intent. Its stale task cannot take a later request's ticket.
        self.window_close_from_page.cancel();
        // A genuine host-window close supersedes every individual-tab intent.
        // Any already queued tab tasks will see that their intent is gone.
        self.closed_pages.borrow_mut().cancel_pending();
        self.tab_closes.borrow_mut().clear();
        let hosts: Vec<_> = self
            .views
            .borrow()
            .iter()
            .filter_map(|tab| tab.view.browser()?.host())
            .collect();
        // Each browser may initiate asynchronous beforeunload handling. Do not
        // short-circuit or tear down the window while any of them still refuses.
        let mut ready = true;
        for host in hosts {
            ready &= host.try_close_browser() != 0;
        }
        ready
    }

    pub(super) fn window_destroyed(&self) -> bool {
        self.destroyed.set(true);
        if let Some(services) = self.toolbar_services.borrow_mut().take() {
            services.downloads.retire();
            // Extension Views have no persistent custody. Its queued work
            // holds only a weak driver, dropped with the destroyed window.
            drop(services);
        }
        self.clear_attachment_notice(None);
        let history = self.history.borrow_mut().take();
        if let Some(history) = history {
            history.retire();
        }
        self.closed_pages.borrow_mut().clear_window();
        self.status_tab.set(None);
        self.page_status.borrow_mut().reset(false);
        self.tab_closes.borrow_mut().clear();
        let shelf = self.shelf.borrow_mut().take();
        drop(shelf);
        let menu = self.app_menu.borrow_mut().take();
        drop(menu); // the destroyed CEF window has already revoked its accelerators
        let titlebar = self.concept_titlebar.borrow_mut().take();
        drop(titlebar);
        let rail = self.vertical_rail.borrow_mut().take();
        drop(rail);
        let timer = self.focus_timer.borrow_mut().take();
        drop(timer); // delayed tickets never own this controller
        let picker = self.picker.borrow_mut().take();
        drop(picker);
        let suggestions = self.address_suggestions.borrow_mut().take();
        drop(suggestions);
        let find_bar = self.find_bar.borrow_mut().take();
        drop(find_bar);
        let views = std::mem::take(&mut *self.views.borrow_mut());
        drop(views);
        self.browsers.borrow().is_empty()
    }

    pub(super) fn present(&self, window: &Window, focus: bool) {
        let active = self.model.borrow().view(u32::MAX).active;
        let views: Vec<_> = self
            .views
            .borrow()
            .iter()
            .map(|tab| (tab.id, tab.view.clone()))
            .collect();
        if self.status_tab.replace(active) != active {
            self.clear_page_info_identity(window);
            self.dismiss_toolbar_panels(window);
            self.clear_attachment_notice(Some(window));
            self.dismiss_history(false);
            self.advance_link_generation();
            let loading = views
                .iter()
                .find(|(id, _)| Some(*id) == active)
                .and_then(|(_, view)| view.browser())
                .is_some_and(|browser| browser.is_loading() != 0);
            self.page_status.borrow_mut().reset(loading);
            page_status::show(window, false);
        }
        for (id, view) in &views {
            if Some(*id) != active {
                view.set_id(0);
                view.set_visible(0);
            }
        }
        if let Some((_, view)) = views.iter().find(|(id, _)| Some(*id) == active) {
            view.set_id(navigation::ACTIVE_VIEW_ID);
            view.set_visible(1);
        }
        self.update_labels(window);
        navigation::synchronize(window);
        self.sync_toolbar(window);
        // A tab switch, open or close replaces the displayed address.
        if let Some(list) = self.suggestions() {
            list.dismiss(window, navigation::address_text(window).as_deref());
        }
        if focus {
            let request = self.model.borrow_mut().take_focus_request();
            match request {
                Some(FocusRequest::Address) => {
                    navigation::focus_address(window);
                }
                Some(FocusRequest::Page(id)) => {
                    if let Some((_, view)) = views.iter().find(|(tab, _)| *tab == id) {
                        view.request_focus();
                    }
                }
                Some(FocusRequest::TabSummary) => {
                    let picker = self.picker.borrow().clone();
                    if let Some(picker) = picker {
                        picker.focus_summary();
                    }
                }
                _ => {}
            }
        }
    }

    pub(super) fn window_resized(&self, window: &Window) {
        if self.destroyed.get() {
            return;
        }
        if window.client_area_bounds_in_screen().width < app_menu::OPEN_PAGE_CLIENT_MIN {
            self.revoke_open_page_copy(window);
        }
        #[cfg(target_os = "linux")]
        self.dismiss_bookmark_create_review(window);
        if let Some(picker) = self.picker.try_borrow().ok().and_then(|slot| slot.clone()) {
            picker.revoke_pin_resized(window);
        }
        if !focus_timer::fits(window)
            && let Some(timer) = self.focus_timer_panel()
        {
            let restore = timer.has_command_focus();
            if timer.hide(window) && restore {
                self.focus_timer_done(window);
            }
        }
        if let Some(menu) = self.menu() {
            menu.sync_page_info_fit(window);
            menu.sync_focus_timer(window);
            // The disposable preview's visible row cap also depends on height.
            menu.sync_bookmark_preview(window);
        }
        let rail = self.vertical_rail.borrow().clone();
        let footer_had_focus = rail.as_ref().is_some_and(|rail| rail.new_tab_has_focus());
        if self.strip_width.get() != client_width(window) && window.view_for_id(TAB_STRIP).is_some()
        {
            if let Some(menu) = self.menu() {
                menu.sync_recent(window);
                menu.sync_tab_suggestions(window);
                menu.sync_tab_order(window);
            }
            self.update_labels(window);
        } else {
            self.sync_rail_new_tab(window);
        }
        if footer_had_focus
            && rail.is_some_and(|rail| !rail.new_tab_has_focus())
            && let Some((_, page)) = self.toolbar_live(window)
        {
            page.request_focus();
        }
        navigation::window_resized(window);
        if let Some(menu) = self.menu() {
            menu.dismiss_toolbar_about_below_breakpoint(window);
            if !navigation::fits_about_toolbar(window) {
                menu.dismiss_toolbar_bookmark(window);
            }
        }
        if !navigation::fits_about_toolbar(window) {
            self.dismiss_toolbar_panels(window);
        }
        self.sync_toolbar(window);
    }

    fn sync_rail_new_tab(&self, window: &Window) {
        let active = {
            let model = self.model.borrow();
            if model.switcher_view().is_some() {
                None
            } else {
                model.view(u32::MAX).active
            }
        };
        let rail = self.vertical_rail.borrow().clone();
        if let Some(rail) = rail {
            rail.sync_new_tab(
                window,
                active,
                self.can_open_tab(),
                self.appearance.get().concept(),
            );
        }
    }

    fn update_labels(&self, window: &Window) {
        let width = client_width(window);
        self.strip_width.set(width);
        let normal_chrome = self
            .window_owner
            .get()
            .is_some_and(|owner| owner.is_normal() && owner.owns(window));
        let concept = normal_chrome && concept_titlebar::fits(window);
        let colors = self.appearance.get().concept();
        let titlebar = self.concept_titlebar.borrow().clone();
        if let Some(titlebar) = titlebar {
            titlebar.present(concept, colors);
        }
        let rail = self.vertical_rail.borrow().clone();
        if let Some(rail) = rail {
            rail.show(concept, colors);
            if concept {
                let (active, rows) = {
                    let model = self.model.borrow();
                    let view = model.view(u32::MAX);
                    let rows = view
                        .visible_tabs
                        .iter()
                        .map(|tab| (tab.id(), tab.title().to_owned()))
                        .collect::<Vec<_>>();
                    (view.active, rows)
                };
                rail.present(&rows, active, colors);
            }
        }
        if normal_chrome {
            navigation::paint_toolbar(window, colors, concept);
        }
        if concept || self.concept_painted.get() {
            let colors = concept.then_some(colors);
            if let Some(menu) = self.menu() {
                menu.set_concept(colors);
            }
            self.concept_painted.set(concept);
        }
        let (active, caption, labels) = {
            let model = self.model.borrow();
            let strip = model.view(strip_model_width(width));
            let caption = strip.active.map_or_else(
                || APP_NAME.to_owned(),
                |_| format!("{APP_NAME} | {}", strip.active_title),
            );
            let labels: Vec<_> = strip
                .visible_tabs
                .iter()
                .map(|tab| {
                    let text: String = tab.title().chars().take(12).collect();
                    let marker = if Some(tab.id()) == strip.active {
                        "◆ "
                    } else {
                        ""
                    };
                    (tab.id(), format!("{marker}{text}"), tab.title().to_owned())
                })
                .collect();
            (strip.active, caption, labels)
        };
        window.set_title(Some(&CefString::from(caption.as_str())));
        let tab_strip = window
            .view_for_id(TAB_STRIP)
            .and_then(|view| view.as_panel());
        if let Some(tab_strip) = tab_strip {
            self.appearance.get().apply_tab_strip(&tab_strip);
            if (tab_strip.is_visible() != 0) == concept {
                tab_strip.set_visible(i32::from(!concept));
            }
        }
        let buttons: Vec<_> = self
            .views
            .borrow()
            .iter()
            .map(|tab| (tab.id, tab.button.clone()))
            .collect();
        for (id, button) in buttons {
            let label = labels.iter().find(|(tab, _, _)| *tab == id);
            if (button.is_visible() != 0) != label.is_some() {
                button.set_visible(i32::from(label.is_some()));
            }
            if let Some((_, compact, full)) = label {
                button.set_text(Some(&CefString::from(compact.as_str())));
                button.set_accessible_name(Some(&CefString::from(full.as_str())));
                self.appearance.get().apply_tab(&button, Some(id) == active);
            }
        }
        self.render_switcher(window);
    }
}

wrap_task! {
    struct OpenRailNewTab {
        tabs: Weak<Tabs>,
        hit: Button,
        receipt: (ToolbarReceipt, u64),
    }

    impl Task {
        fn execute(&self) {
            if let Some(tabs) = self.tabs.upgrade() {
                tabs.finish_rail_new_tab(&self.hit, self.receipt);
            }
        }
    }
}

wrap_button_delegate! {
    struct TabButton {
        tabs: Weak<Tabs>,
        id: TabId,
    }

    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: CHIP_WIDTH, height: 30 }
        }
    }

    impl ButtonDelegate {
        fn on_button_pressed(&self, button: Option<&mut Button>) {
            if let (Some(tabs), Some(window)) =
                (self.tabs.upgrade(), button.and_then(|button| button.window()))
            {
                tabs.activate(&window, self.id);
            }
        }
    }
}

wrap_task! {
    struct CloseRailTab {
        tabs: Weak<Tabs>,
        id: TabId,
        hit: Button,
        receipt: RailCloseReceipt,
    }

    impl Task {
        fn execute(&self) {
            if let Some(tabs) = self.tabs.upgrade() {
                tabs.finish_rail_close(self.id, &self.hit, self.receipt);
            }
        }
    }
}

wrap_task! {
    struct FinishNewTabPage {
        tabs: Weak<Tabs>,
        source: Button,
        expected: (ToolbarReceipt, symul::launch::NewTabPage),
    }

    impl Task {
        fn execute(&self) {
            if currently_on(ThreadId::UI) != 0
                && let Some(tabs) = self.tabs.upgrade()
            {
                tabs.finish_new_tab_page(&self.source, self.expected);
            }
        }
    }
}

wrap_task! {
    struct FinishTabPlacement {
        tabs: Weak<Tabs>,
        source: Button,
        expected: TabPlacementTarget,
    }

    impl Task {
        fn execute(&self) {
            if currently_on(ThreadId::UI) != 0
                && let Some(tabs) = self.tabs.upgrade()
            {
                tabs.finish_tab_placement(&self.source, self.expected);
            }
        }
    }
}

wrap_task! {
    struct OpenPageCopy {
        tabs: Weak<Tabs>,
        button: Button,
        target: OpenPageTarget,
        epoch: u64,
    }

    impl Task {
        fn execute(&self) {
            if let Some(tabs) = self.tabs.upgrade() {
                tabs.finish_open_page_copy(&self.button, self.target, self.epoch);
            }
        }
    }
}

wrap_task! {
    struct CloseNormalWindowFromPage {
        tabs: Weak<Tabs>,
        ticket: u64,
        browser_id: i32,
        source: PageWindowSource,
    }

    impl Task {
        fn execute(&self) {
            if let Some(tabs) = self.tabs.upgrade() {
                tabs.finish_normal_window_close_from_page(self.ticket, self.browser_id, self.source);
            }
        }
    }
}

wrap_task! {
    struct FinishTabClose {
        tabs: Weak<Tabs>,
        id: TabId,
    }

    impl Task {
        fn execute(&self) {
            if let Some(tabs) = self.tabs.upgrade() {
                tabs.finish_tab_close(self.id);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn posted_window_close_ticket_is_single_use_and_cannot_take_a_later_request() {
        let queue = PageWindowCloseQueue::default();
        let first = queue.reserve().unwrap();
        assert_eq!(queue.reserve(), None);
        queue.cancel();
        let second = queue.reserve().unwrap();
        assert_ne!(first, second);
        assert!(!queue.take(first));
        assert_eq!(queue.reserve(), None);
        assert!(queue.take(second));
        assert!(!queue.take(second));
        queue.serial.set(u64::MAX);
        assert_eq!(queue.reserve(), None);
    }

    #[test]
    fn ordinal_slots_follow_live_order_even_when_the_strip_has_no_chips() {
        let mut model = Chrome::default();
        let a = model.open_tab("A").unwrap();
        let b = model.open_tab("B").unwrap();
        let c = model.open_tab("C").unwrap();
        assert!(model.view(strip_model_width(320)).visible_tabs.is_empty());
        let at = |model: &Chrome, index| {
            select_from_order(
                model.view(u32::MAX).visible_tabs,
                None,
                TabSelection::Ordinal(index),
            )
        };
        assert_eq!(
            [at(&model, 0), at(&model, 1), at(&model, 2)],
            [Some(a), Some(b), Some(c)]
        );
        assert_eq!(at(&model, 5), None);
        assert!(model.move_active_tab(TabMove::Earlier));
        assert_eq!(model.view(u32::MAX).active, Some(c));
        assert_eq!(at(&model, 1), Some(c));
        assert_eq!(at(&model, 2), Some(b));
        assert!(model.close_tab(b));
        assert_eq!(at(&model, 2), None);
    }

    #[test]
    fn last_tab_follows_order_without_fitted_chips_or_recency() {
        let mut model = Chrome::default();
        let last = |model: &Chrome| {
            select_from_order(model.view(u32::MAX).visible_tabs, None, TabSelection::Last)
        };
        assert_eq!(last(&model), None);
        let a = model.open_tab("A").unwrap();
        assert_eq!(last(&model), Some(a));
        let b = model.open_tab("B").unwrap();
        let c = model.open_tab("C").unwrap();
        assert!(model.view(strip_model_width(320)).visible_tabs.is_empty());
        assert_eq!(last(&model), Some(c));
        assert!(model.move_active_tab(TabMove::Earlier));
        assert_eq!(model.view(u32::MAX).active, Some(c));
        assert_eq!(last(&model), Some(b));
        assert!(model.close_tab(b));
        assert_eq!(last(&model), Some(c));
    }

    #[test]
    fn relative_selection_wraps_in_logical_order_without_fitted_chips() {
        let mut model = Chrome::default();
        assert_eq!(adjacent_tab(&model, Cycle::Forward), None);
        let a = model.open_tab("A").unwrap();
        assert_eq!(adjacent_tab(&model, Cycle::Backward), None);
        let b = model.open_tab("B").unwrap();
        let c = model.open_tab("C").unwrap();
        assert!(model.view(strip_model_width(320)).visible_tabs.is_empty());
        assert_eq!(adjacent_tab(&model, Cycle::Forward), Some(a));
        assert_eq!(adjacent_tab(&model, Cycle::Backward), Some(b));
        assert!(model.activate_tab(a));
        assert_eq!(adjacent_tab(&model, Cycle::Forward), Some(b));
        assert_eq!(adjacent_tab(&model, Cycle::Backward), Some(c));
        assert!(model.close_tab(c));
        let strip = model.view(u32::MAX);
        assert_eq!(
            select_from_order(
                strip.visible_tabs,
                Some(c),
                TabSelection::Relative(Cycle::Forward),
            ),
            None
        );
    }

    #[test]
    fn fitted_strip_uses_real_summary_padding_and_chip_width() {
        let mut model = Chrome::default();
        let ids: Vec<_> = (1..=MAX_TABS)
            .map(|number| model.open_tab(&format!("Fixture {number}")).unwrap())
            .collect();
        for (client_width, expected) in [
            (300, 0),
            (320, 0),
            (407, 0),
            (408, 1),
            (519, 1),
            (520, 2),
            (967, 5),
            (968, 6),
            (1000, 6),
        ] {
            let view = model.view(strip_model_width(client_width));
            assert_eq!(view.visible_tabs.len(), expected);
            assert_eq!(view.active, ids.last().copied());
            if expected > 0 {
                assert!(
                    view.visible_tabs
                        .iter()
                        .any(|tab| Some(tab.id()) == view.active)
                );
            }
        }
        assert_eq!(CHIP_WIDTH + STRIP_GAP, 112);
    }

    #[test]
    fn tab_cycle_wraps_in_both_directions_despite_a_hidden_strip() {
        let mut model = Chrome::default();
        let ids: Vec<_> = (1..=MAX_TABS)
            .map(|number| model.open_tab(&format!("Fixture {number}")).unwrap())
            .collect();
        assert!(model.view(strip_model_width(320)).visible_tabs.is_empty());
        for &expected in &ids {
            assert_eq!(adjacent_tab(&model, Cycle::Forward), Some(expected));
            assert!(model.activate_tab(expected));
        }
        for &expected in ids.iter().rev().cycle().skip(1).take(MAX_TABS) {
            assert_eq!(adjacent_tab(&model, Cycle::Backward), Some(expected));
            assert!(model.activate_tab(expected));
        }
    }
}
