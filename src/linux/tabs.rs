//! Live Linux tab views driven by the renderer-independent Chrome model.

use std::{
    cell::{Cell, RefCell},
    collections::HashSet,
    rc::{Rc, Weak},
};

use cef::*;
use symul_chrome::{Chrome, FocusRequest, TabId};

use super::{APP_NAME, PageClient, PageViewStyle, navigation};

const MAX_TABS: usize = 2;
const TAB_STRIP: i32 = 110;
const CONTENT_DECK: i32 = 111;
const NEW_TAB: i32 = 112;
const CYCLE_TAB: i32 = 113;

struct LiveView {
    id: TabId,
    view: BrowserView,
    button: LabelButton,
}

#[derive(Default)]
pub(super) struct Tabs {
    model: RefCell<Chrome>,
    views: RefCell<Vec<LiveView>>,
    browsers: RefCell<HashSet<TabId>>,
    destroyed: Cell<bool>,
}

impl Tabs {
    pub(super) fn install(self: &Rc<Self>, window: &Window, initial_address: &str) -> Option<()> {
        let navigation = navigation::toolbar(window)?;
        let strip = panel_create(None)?;
        strip.set_id(TAB_STRIP);
        strip.set_to_box_layout(Some(&BoxLayoutSettings {
            horizontal: 1,
            between_child_spacing: 6,
            inside_border_insets: Insets {
                top: 3,
                left: 8,
                bottom: 3,
                right: 8,
            },
            cross_axis_alignment: AxisAlignment::STRETCH,
            ..BoxLayoutSettings::default()
        }))?;
        let deck = panel_create(None)?;
        deck.set_id(CONTENT_DECK);
        deck.set_to_fill_layout()?;

        let column = window.set_to_box_layout(Some(&BoxLayoutSettings {
            horizontal: 0,
            cross_axis_alignment: AxisAlignment::STRETCH,
            ..BoxLayoutSettings::default()
        }))?;
        window.add_child_view(Some(&mut View::from(&navigation)));
        window.add_child_view(Some(&mut View::from(&strip)));
        let mut deck_view = View::from(&deck);
        window.add_child_view(Some(&mut deck_view));
        column.set_flex_for_view(Some(&mut deck_view), 1);
        window.set_accelerator(NEW_TAB, 84, 0, 1, 0, 1);
        window.set_accelerator(CYCLE_TAB, 9, 0, 1, 0, 1);

        self.open(window, initial_address)
    }

    pub(super) fn on_accelerator(self: &Rc<Self>, window: &Window, command: i32) -> bool {
        match command {
            NEW_TAB => {
                if let Ok(address) = symul::launch::destination([] as [&str; 0]) {
                    let _ = self.open(window, &address);
                }
                true
            }
            CYCLE_TAB => {
                let alternate = {
                    let model = self.model.borrow();
                    let strip = model.view(u32::MAX);
                    strip
                        .visible_tabs
                        .iter()
                        .find(|tab| Some(tab.id()) != strip.active)
                        .map(symul_chrome::Tab::id)
                };
                if let Some(alternate) = alternate {
                    self.activate(window, alternate);
                }
                true
            }
            _ => false,
        }
    }

    fn open(self: &Rc<Self>, window: &Window, address: &str) -> Option<()> {
        if self.destroyed.get() || self.views.borrow().len() >= MAX_TABS {
            return None;
        }
        let strip = window.view_for_id(TAB_STRIP)?.as_panel()?;
        let deck = window.view_for_id(CONTENT_DECK)?.as_panel()?;
        let id = self.model.borrow_mut().open_tab("")?;
        let mut button_delegate = TabButton::new(Rc::downgrade(self), id);
        let button = label_button_create(
            Some(&mut button_delegate),
            Some(&CefString::from("Untitled tab")),
        );
        let mut client = PageClient::new(Rc::downgrade(self), id);
        let mut view_delegate = PageViewStyle::new();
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
            self.model.borrow_mut().close_tab(id);
            return None;
        };
        self.views.borrow_mut().push(LiveView {
            id,
            button: button.clone(),
            view: view.clone(),
        });
        strip.add_child_view(Some(&mut View::from(&button)));
        deck.add_child_view(Some(&mut View::from(&view)));
        self.present(window, true);
        Some(())
    }

    fn activate(&self, window: &Window, id: TabId) {
        if self.destroyed.get() {
            return;
        }
        let activated = self.model.borrow_mut().activate_tab(id);
        if activated {
            self.present(window, true);
        }
    }

    pub(super) fn is_active(&self, id: TabId) -> bool {
        self.model.borrow().view(u32::MAX).active == Some(id)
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

    pub(super) fn browser_created(&self, id: TabId) {
        self.browsers.borrow_mut().insert(id);
    }

    pub(super) fn browser_closed(&self, id: TabId, window: Option<&Window>) -> bool {
        self.browsers.borrow_mut().remove(&id);
        self.model.borrow_mut().close_tab(id);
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
            && !self.destroyed.get()
            && let Some(window) = window
        {
            self.present(window, false);
        }
        empty
    }

    pub(super) fn can_close_window(&self) -> bool {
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
                _ => {}
            }
        }
    }

    fn update_labels(&self, window: &Window) {
        let (caption, labels) = {
            let model = self.model.borrow();
            let strip = model.view(u32::MAX);
            let caption = strip.active.map_or_else(
                || APP_NAME.to_owned(),
                |_| format!("{APP_NAME} | {}", strip.active_title),
            );
            let labels: Vec<_> = strip
                .visible_tabs
                .iter()
                .map(|tab| {
                    let text: String = tab.title().chars().take(28).collect();
                    let marker = if Some(tab.id()) == strip.active {
                        "◆ "
                    } else {
                        ""
                    };
                    (tab.id(), format!("{marker}{text}"))
                })
                .collect();
            (caption, labels)
        };
        window.set_title(Some(&CefString::from(caption.as_str())));
        let buttons: Vec<_> = self
            .views
            .borrow()
            .iter()
            .map(|tab| (tab.id, tab.button.clone()))
            .collect();
        for (id, button) in buttons {
            if let Some((_, label)) = labels.iter().find(|(tab, _)| *tab == id) {
                button.set_text(Some(&CefString::from(label.as_str())));
                button.set_accessible_name(Some(&CefString::from(label.as_str())));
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
            Size { width: 174, height: 30 }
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
