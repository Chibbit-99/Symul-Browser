//! Detached, explicitly invoked Linux native overlay experiment; never a product binary.

#[cfg(all(target_os = "linux", feature = "desktop"))]
mod fixture {
    use std::{
        cell::{Cell, RefCell},
        env,
        ffi::CString,
        os::unix::ffi::OsStrExt,
        path::PathBuf,
        ptr,
        rc::{Rc, Weak},
    };

    use cef::*;

    const RAIL: i32 = 252;
    const GUTTER: i32 = 8;
    const TOP: i32 = 64;
    const EXTRA_ROW: i32 = 32;
    const FIELD_ID: i32 = 220;
    const ROW_BUTTON_ID: i32 = 221;
    const KEY_F8: i32 = 0x77;
    const SENTINEL: &str = "qzx";
    const TITLE: &str = "Symul Overlay Ownership Fixture";

    #[derive(Clone)]
    struct Mounted {
        window: Window,
        overlay: OverlayController,
        body: Panel,
        rail: Panel,
        anchor: Panel,
        deck: Panel,
        gutter: Panel,
        pages: [BrowserView; 2],
        chrome: Option<RootChrome>,
    }

    #[derive(Clone)]
    struct RootChrome {
        field: Textfield,
        row: Panel,
        button: LabelButton,
    }

    type NativeRect = (i32, i32, i32, i32);

    #[derive(Clone, Copy, PartialEq, Eq)]
    struct Geometry {
        overlay: NativeRect,
        children: [NativeRect; 3],
    }

    #[derive(Default)]
    struct State {
        mounted: RefCell<Option<Mounted>>,
        widths: Cell<[i32; 2]>,
        ids: Cell<[i32; 2]>,
        loaded: Cell<u8>,
        retired: Cell<u8>,
        attached: Cell<[u8; 2]>,
        input_closed: Cell<bool>,
        did_close: Cell<bool>,
        failed: Cell<bool>,
        resizing: Cell<bool>,
        client: Cell<i32>,
        crossed: Cell<bool>,
        boundary_survivor: Cell<Option<usize>>,
        committed: Cell<Option<Geometry>>,
        peer_focusable: Cell<i32>,
        root_chrome: Cell<bool>,
        field_seeded: Cell<bool>,
        field_blurred: Cell<bool>,
        chrome_projected: Cell<bool>,
        chrome_row_hit: Cell<bool>,
    }

    fn rect(r: Rect) -> (i32, i32, i32, i32) {
        (r.x, r.y, r.width, r.height)
    }

    fn same(a: &View, b: &View) -> bool {
        a.is_valid() != 0 && b.is_valid() != 0 && a.is_same(Some(&mut b.clone())) != 0
    }

    fn cut(width: i32) -> Option<[i32; 2]> {
        let usable = width.checked_sub(GUTTER)?;
        (usable >= 480).then_some([(usable + 1) / 2, usable / 2])
    }

    impl State {
        fn fail(&self, reason: &str) {
            if !self.failed.replace(true) {
                eprintln!("Overlay owner no-go: {reason}.");
            }
        }

        fn snapshot(&self) -> Option<Mounted> {
            self.mounted.borrow().clone()
        }

        fn root_field(&self, field: &Textfield) -> Option<Mounted> {
            let m = self.snapshot()?;
            let chrome = m.chrome.as_ref()?;
            let root = View::from(&m.window);
            let view = View::from(field);
            let valid = !self.input_closed.get()
                && !self.failed.get()
                && m.window.is_active() != 0
                && same(&view, &View::from(&chrome.field))
                && field.window().is_some_and(|w| same(&View::from(&w), &root))
                && m.window.view_for_id(FIELD_ID).is_some_and(|v| same(&v, &view))
                && field.is_attached() != 0
                && field.is_drawn() != 0
                && field.is_enabled() != 0
                && field.is_focusable() != 0
                && field.has_focus() != 0;
            valid.then_some(m)
        }

        fn live_documents(&self, m: &Mounted) -> bool {
            self.loaded.get() == 3
                && self.attached.get() == [1, 1]
                && m.pages.iter().enumerate().all(|(index, pane)| {
                    pane.browser().is_some_and(|b| {
                        b.is_valid() != 0
                            && b.identifier() == self.ids.get()[index]
                            && b.main_frame().is_some_and(|f| f.is_valid() != 0 && f.is_main() != 0)
                    })
                })
        }

        fn project_root_row(&self, field: &Textfield) -> Option<()> {
            let m = self.root_field(field)?;
            let chrome = m.chrome.as_ref()?;
            if !self.field_seeded.get()
                || self.chrome_projected.get()
                || CefString::from(&field.text()).to_string() != SENTINEL
                || !self.live_documents(&m)
                || !m.owns_views("before root row")
            {
                return None;
            }
            let client = rect(m.window.client_area_bounds_in_screen());
            let original = m.geometry();
            let original_deck = rect(m.deck.bounds());
            if (client.2, client.3) != (1252, 650)
                || original.overlay != (RAIL, TOP, 1000, 586)
                || self.committed.get() != Some(original)
                || chrome.row.is_visible() != 0
                || chrome.row.is_drawn() != 0
            {
                return None;
            }
            self.field_blurred.set(false);
            chrome.row.set_visible(1);
            m.window.layout();
            if rect(m.window.client_area_bounds_in_screen()) != client
                || m.geometry() != original
                || rect(m.deck.bounds()) != original_deck
                || self.field_blurred.get()
                || self.root_field(field).is_none()
            {
                eprintln!("Root row shifted live content, moved the client, or blurred the editor before projection.");
                return None;
            }

            let body = m.body.bounds();
            let anchor = m.anchor.bounds();
            let target = Rect {
                x: body.x + anchor.x,
                y: body.y + anchor.y,
                width: anchor.width,
                height: anchor.height,
            };
            let wanted = Geometry {
                overlay: (RAIL, TOP + EXTRA_ROW, 1000, 554),
                children: [(0, 0, 496, 554), (496, 0, 8, 554), (504, 0, 496, 554)],
            };
            if rect(target.clone()) != wanted.overlay
                || rect(chrome.row.bounds()) != (0, TOP, 1252, EXTRA_ROW)
            {
                eprintln!("Root row/anchor did not settle at the specified native rectangles.");
                return None;
            }
            m.overlay.set_bounds(Some(&target));
            if m.geometry() != wanted
                || rect(m.window.client_area_bounds_in_screen()) != client
                || self.field_blurred.get()
                || self.root_field(field).is_none()
                || CefString::from(&field.text()).to_string() != SENTINEL
                || chrome.row.is_drawn() == 0
                || !self.live_documents(&m)
                || !m.owns_views("after root row")
            {
                eprintln!("Explicit root-row projection changed focus/owner or missed exact geometry.");
                return None;
            }
            self.committed.set(Some(wanted));
            self.chrome_projected.set(true);
            eprintln!("Overlay owner: same 1252x650 client, root field retained, deck top 64 -> 96.");
            Some(())
        }

        fn coordinate(&self, native: &Window) -> Option<()> {
            let m = self.snapshot()?;
            if self.input_closed.get() || self.failed.get() {
                return None;
            }
            let width = native.client_area_bounds_in_screen().width;
            // The harness intentionally controls the width sequence, not
            // production handling of every intermediate WM width.
            let previous = self.client.get();
            if width == previous {
                return Some(());
            }
            let survivor = self.boundary_survivor.get().unwrap_or(0);
            let boundary = self.boundary_survivor.get().is_some();
            let suspend = boundary && (previous, width) == (489, 487);
            let resume = boundary && (previous, width) == (487, 488);
            if !matches!((previous, width), (0, 1252) | (1252, 489)) && !suspend && !resume {
                return Some(());
            }
            if self.resizing.replace(true) {
                self.fail("recursive outer resize");
                return None;
            }
            let result = (|| {
                let host = View::from(native);
                if !same(&host, &View::from(&m.window)) {
                    self.fail("resize belongs to a different top-level window");
                    return None;
                }
                if !m.owns_views("before projection") {
                    return None;
                }
                let original = m.geometry();
                let old = original.overlay;
                if previous != 0
                    && (self.loaded.get() != 3
                        || !m.pages.iter().enumerate().all(|(index, pane)| {
                            pane.browser().is_some_and(|b| {
                                b.is_valid() != 0 && b.identifier() == self.ids.get()[index]
                            })
                        })
                        || self.attached.get() != [1, 1]
                        || self.committed.get() != Some(original))
                {
                    self.fail("late host resize changed the old owned deck");
                    return None;
                }

                // Resize only the non-content anchor tree, not the overlay.
                m.rail.set_visible(i32::from(width == 1252));
                native.layout();
                if m.geometry() != original {
                    self.fail("inert rail/anchor layout changed overlay or browser bounds");
                    return None;
                }
                let body = m.body.bounds();
                let anchor = m.anchor.bounds();
                let target = Rect {
                    x: body.x + anchor.x,
                    y: body.y + anchor.y,
                    width: anchor.width,
                    height: anchor.height,
                };
                let expected = if width == 1252 { (RAIL, 1000) } else { (0, width) };
                if (target.x, target.width) != expected || target.y != TOP || target.height <= 0 {
                    eprintln!("Overlay anchor mismatch: {:?}", rect(target.clone()));
                    return None;
                }
                let peer_index = 1 - survivor;
                let peer = &m.pages[peer_index];
                let widths = if suspend {
                    // Retain the hidden pane's actual 489px partition: A=241, B=240.
                    let mut widths = self.widths.get();
                    widths[survivor] = target.width;
                    widths
                } else {
                    cut(target.width)?
                };
                self.widths.set(widths);
                if suspend {
                    if peer.is_enabled() == 0 || peer.is_drawn() == 0 {
                        self.fail("pre-suspend browser was not an interactive visible peer");
                        return None;
                    }
                    self.peer_focusable.set(peer.is_focusable());
                    peer.set_enabled(0);
                    peer.set_focusable(0);
                    peer.set_visible(0);
                    m.gutter.set_visible(0);
                    if peer.is_visible() != 0 || peer.is_drawn() != 0
                        || peer.is_enabled() != 0 || peer.is_focusable() != 0
                        || m.gutter.is_visible() != 0 || m.gutter.is_drawn() != 0
                    {
                        self.fail("suspended peer or gutter remained active before projection");
                        return None;
                    }
                }
                if resume {
                    if peer.is_enabled() != 0 || peer.is_focusable() != 0 || peer.is_visible() != 0 {
                        self.fail("peer was not isolated at restore entry");
                        return None;
                    }
                    m.gutter.set_visible(1);
                    peer.set_visible(1);
                }
                m.overlay.set_bounds(Some(&target));
                if self.client.get() == 0 && (old.2, old.3) == (target.width, target.height) {
                    // Overlay bounds updates of position alone don't resize or
                    // lay out the pre-sized deck. Its children were added after
                    // sizing, so flush their pending *initial* Box layout once.
                    m.deck.layout();
                    eprintln!("Overlay initial projection: flushed pre-sized deck after positioning.");
                }
                let actual = rect(m.overlay.bounds());
                let expected = rect(target.clone());
                let actual_children = [
                    rect(m.pages[0].bounds()),
                    rect(m.gutter.bounds()),
                    rect(m.pages[1].bounds()),
                ];
                let expected_children = [
                    (0, 0, widths[0], target.height),
                    (widths[0], 0, GUTTER, target.height),
                    (widths[0] + GUTTER, 0, widths[1], target.height),
                ];
                let valid_rectangles = if suspend {
                    actual_children[2 * survivor] == (0, 0, target.width, target.height)
                        && m.pages[survivor].is_drawn() != 0
                        && m.pages[survivor].is_enabled() != 0
                        && (survivor == 0
                            || actual_children[2 * peer_index] == original.children[2 * peer_index])
                        && peer.is_visible() == 0 && peer.is_drawn() == 0 && peer.is_enabled() == 0
                        && peer.is_focusable() == 0
                        && m.gutter.is_visible() == 0 && m.gutter.is_drawn() == 0
                } else {
                    actual_children == expected_children
                };
                if actual != expected || !valid_rectangles {
                    eprintln!(
                        "Overlay projection mismatch: client={width}, initial={},                          old={old:?}, expected={expected:?} actual={actual:?},                          expected_children={expected_children:?}, actual_children={actual_children:?}.",
                        self.client.get() == 0,
                    );
                    return None;
                }
                if !m.owns_views("after projection") {
                    return None;
                }
                if resume {
                    if peer.is_enabled() != 0 || peer.is_focusable() != 0 || peer.is_drawn() == 0 {
                        self.fail("cant restore native peer before exact controlled placement");
                        return None;
                    }
                    peer.set_focusable(self.peer_focusable.get());
                    peer.set_enabled(1);
                    if peer.is_enabled() == 0 || m.geometry().children != expected_children
                        || !m.owns_views("after peer input restore")
                    {
                        self.fail("could not restore native peer input at verified bounds");
                        return None;
                    }
                }
                self.client.set(width);
                self.committed.set(Some(m.geometry()));
                if previous == 1252 && width == 489 {
                    self.crossed.set(true);
                    eprintln!(
                        "Overlay owner: preserved initial deck and both pane bounds until explicit 489px projection."
                    );
                }
                if suspend {
                    let (lead, hidden) = if survivor == 0 { ("A", "B") } else { ("B", "A") };
                    eprintln!(
                        "Overlay owner: committed client 487; {lead} only, {hidden} hidden and input disabled."
                    );
                } else {
                    eprintln!("Overlay owner: committed client {width}, pane widths {widths:?}.");
                }
                Some(())
            })();
            self.resizing.set(false);
            result
        }
    }

    impl Mounted {
        fn geometry(&self) -> Geometry {
            Geometry {
                overlay: rect(self.overlay.bounds()),
                children: [
                    rect(self.pages[0].bounds()),
                    rect(self.gutter.bounds()),
                    rect(self.pages[1].bounds()),
                ],
            }
        }

        fn owns_views(&self, stage: &str) -> bool {
            let expected = View::from(&self.window);
            let controller = [
                self.overlay.is_valid() != 0,
                self.overlay.docking_mode() == DockingMode::CUSTOM,
                self.overlay.window().is_some_and(|w| same(&View::from(&w), &expected)),
                self.overlay.contents_view().is_some_and(|v| same(&v, &View::from(&self.deck))),
                self.deck.child_view_count() == 3,
            ];
            if !controller.iter().all(|&ok| ok) {
                eprintln!(
                    "Overlay owner check {stage}: valid/custom/host/content/three-child={controller:?}."
                );
                return false;
            }
            for (index, pane) in self.pages.iter().enumerate() {
                let checks = [
                    pane.is_valid() != 0,
                    pane.is_attached() != 0,
                    pane.runtime_style() == RuntimeStyle::ALLOY,
                    pane.window().is_some_and(|w| same(&View::from(&w), &expected)),
                    pane.parent_view().is_some_and(|v| same(&v, &View::from(&self.deck))),
                    self.deck.child_view_at(if index == 0 { 0 } else { 2 })
                        .is_some_and(|v| same(&v, &View::from(pane))),
                ];
                if !checks.iter().all(|&ok| ok) {
                    eprintln!(
                        "Overlay owner check {stage} pane {index}:                          valid/attached/alloy/host/parent/ordered-child={checks:?}."
                    );
                    return false;
                }
            }
            true
        }
    }

    wrap_panel_delegate! {
        struct Fixed { size: Size, color: u32 }
        impl ViewDelegate {
            fn preferred_size(&self, _v: Option<&mut View>) -> Size {
                self.size.clone()
            }
            fn on_theme_changed(&self, view: Option<&mut View>) {
                if let Some(view) = view {
                    view.set_background_color(self.color);
                }
            }
        }
        impl PanelDelegate {}
    }

    fn fixed(width: i32, height: i32, color: u32) -> Option<Panel> {
        let mut delegate = Fixed::new(Size { width, height }, color);
        let panel = panel_create(Some(&mut delegate))?;
        panel.set_background_color(color);
        Some(panel)
    }

    wrap_browser_view_delegate! {
        struct PaneStyle { state: Weak<State>, index: usize }
        impl ViewDelegate {
            fn preferred_size(&self, _v: Option<&mut View>) -> Size {
                let width = self.state.upgrade().map_or(0, |s| s.widths.get()[self.index]);
                Size { width, height: 1 }
            }
            fn on_parent_view_changed(
                &self, _view: Option<&mut View>, added: i32, _parent: Option<&mut View>,
            ) {
                if let Some(s) = self.state.upgrade() {
                    let mut marks = s.attached.get();
                    if added != 0 {
                        marks[self.index] = marks[self.index].saturating_add(1);
                        s.attached.set(marks);
                    } else if !s.input_closed.get() {
                        s.fail("BrowserView detached before close");
                    }
                }
            }
        }
        impl BrowserViewDelegate {
            fn browser_runtime_style(&self) -> RuntimeStyle { RuntimeStyle::ALLOY }
        }
    }

    wrap_client! {
        struct PaneClient { state: Weak<State>, index: usize, address: String }
        impl Client {
            fn life_span_handler(&self) -> Option<LifeSpanHandler> {
                Some(PaneLifetime::new(self.state.clone(), self.index))
            }
            fn load_handler(&self) -> Option<LoadHandler> {
                Some(PaneLoad::new(self.state.clone(), self.index, self.address.clone()))
            }
        }
    }

    wrap_load_handler! {
        struct PaneLoad { state: Weak<State>, index: usize, address: String }
        impl LoadHandler {
            fn on_load_end(&self, browser: Option<&mut Browser>, frame: Option<&mut Frame>, status: i32) {
                let (Some(state), Some(browser), Some(frame)) = (self.state.upgrade(), browser, frame)
                else { return };
                if frame.is_main() == 0 { return; }
                let ok = frame.is_valid() != 0 && browser.identifier() == state.ids.get()[self.index]
                    && status == 200 && CefString::from(&frame.url()).to_string() == self.address;
                if !ok || state.loaded.get() & (1 << self.index) != 0 {
                    state.fail("unexpected main document or extra load");
                    return;
                }
                state.loaded.set(state.loaded.get() | (1 << self.index));
            }
        }
    }

    wrap_life_span_handler! {
        struct PaneLifetime { state: Weak<State>, index: usize }
        impl LifeSpanHandler {
            fn on_after_created(&self, browser: Option<&mut Browser>) {
                let (Some(s), Some(browser)) = (self.state.upgrade(), browser) else { return };
                let mut ids = s.ids.get();
                if browser.identifier() <= 0 || ids[self.index] != 0 || ids.contains(&browser.identifier()) {
                    s.fail("duplicate or invalid browser identity");
                    return;
                }
                ids[self.index] = browser.identifier();
                s.ids.set(ids);
            }

            fn on_before_close(&self, browser: Option<&mut Browser>) {
                let (Some(s), Some(browser)) = (self.state.upgrade(), browser) else { return };
                let flag = 1 << self.index;
                if !s.input_closed.get() || s.ids.get()[self.index] != browser.identifier()
                    || s.retired.get() & flag != 0
                {
                    s.fail("unexpected close identity");
                    return;
                }
                s.retired.set(s.retired.get() | flag);
                if s.retired.get() == 3 && let Some(m) = s.snapshot() {
                    let mut task = CloseWindow::new(m.window);
                    if post_task(ThreadId::UI, Some(&mut task)) == 0 {
                        s.fail("unable to queue final window close");
                    }
                }
            }
        }
    }

    wrap_task! {
        struct CloseWindow { window: Window }
        impl Task {
            fn execute(&self) { self.window.close(); }
        }
    }

    fn pair_view(state: &Rc<State>, port: u16, index: usize) -> Option<BrowserView> {
        let leaf = if index == 0 { "a" } else { "b" };
        let address = format!("http://127.0.0.1:{port}/symul-split-fixture-{leaf}");
        let mut delegate = PaneStyle::new(Rc::downgrade(state), index);
        let mut client = PaneClient::new(Rc::downgrade(state), index, address.clone());
        browser_view_create(
            Some(&mut client), Some(&CefString::from(address.as_str())),
            Some(&BrowserSettings::default()), None, None, Some(&mut delegate),
        )
    }

    wrap_textfield_delegate! {
        struct RootEditor { state: Weak<State> }
        impl ViewDelegate {
            fn on_blur(&self, _view: Option<&mut View>) {
                if let Some(s) = self.state.upgrade() {
                    s.field_blurred.set(true);
                }
            }
        }
        impl TextfieldDelegate {
            fn on_after_user_action(&self, field: Option<&mut Textfield>) {
                let (Some(s), Some(field)) = (self.state.upgrade(), field) else { return };
                let text = CefString::from(&field.text()).to_string();
                if s.field_seeded.get() && text != SENTINEL {
                    s.fail("root editor text changed after seed");
                } else if text == SENTINEL && s.root_field(field).is_some()
                    && !s.field_seeded.replace(true)
                {
                    eprintln!("Overlay chrome: native root editor received qzx.");
                }
            }

            fn on_key_event(&self, field: Option<&mut Textfield>, event: Option<&KeyEvent>) -> i32 {
                let (Some(s), Some(field), Some(event)) = (self.state.upgrade(), field, event)
                else { return 0 };
                if event.type_ != KeyEventType::RAWKEYDOWN || event.windows_key_code != KEY_F8 {
                    return 0;
                }
                if s.project_root_row(field).is_none() {
                    s.fail("root-editor focus or same-size chrome projection");
                }
                1
            }
        }
    }

    wrap_label_button_delegate! {
        struct RootWitness { state: Weak<State> }
        impl ViewDelegate {}
        impl ButtonDelegate {
            fn on_button_pressed(&self, button: Option<&mut Button>) {
                let (Some(s), Some(button)) = (self.state.upgrade(), button) else { return };
                let accepted = s.snapshot().is_some_and(|m| {
                    let Some(chrome) = m.chrome.as_ref() else { return false };
                    let root = View::from(&m.window);
                    let actual = View::from(&*button);
                    s.chrome_projected.get()
                        && !s.input_closed.get()
                        && !s.failed.get()
                        && m.window.is_active() != 0
                        && same(&actual, &View::from(&chrome.button))
                        && button.window().is_some_and(|w| same(&View::from(&w), &root))
                        && m.window.view_for_id(ROW_BUTTON_ID).is_some_and(|v| same(&v, &actual))
                        && button.is_drawn() != 0 && button.is_enabled() != 0
                        && m.geometry().overlay == (RAIL, TOP + EXTRA_ROW, 1000, 554)
                });
                if !accepted || s.chrome_row_hit.replace(true) {
                    s.fail("unexpected root row input owner or duplicate click");
                    return;
                }
                eprintln!("Overlay chrome: actual root button received the formerly covered click.");
            }
        }
        impl LabelButtonDelegate {}
    }

    fn root_chrome(state: &Rc<State>, top: &Panel) -> Option<RootChrome> {
        let horizontal = BoxLayoutSettings {
            horizontal: 1,
            cross_axis_alignment: AxisAlignment::STRETCH,
            ..BoxLayoutSettings::default()
        };
        let mut editor = RootEditor::new(Rc::downgrade(state));
        let field = textfield_create(Some(&mut editor))?;
        field.set_id(FIELD_ID);
        field.set_accessible_name(Some(&CefString::from("Fixture address")));
        let top_layout = top.set_to_box_layout(Some(&horizontal))?;
        let mut field_view = View::from(&field);
        top.add_child_view(Some(&mut field_view));
        top_layout.set_flex_for_view(Some(&mut field_view), 1);

        let row = fixed(1, EXTRA_ROW, 0xff281e42)?;
        row.set_visible(0);
        let row_layout = row.set_to_box_layout(Some(&horizontal))?;
        let mut press = RootWitness::new(Rc::downgrade(state));
        let button = label_button_create(Some(&mut press), Some(&CefString::from("Root witness")))?;
        button.set_id(ROW_BUTTON_ID);
        let mut button_view = View::from(&button);
        row.add_child_view(Some(&mut button_view));
        row_layout.set_flex_for_view(Some(&mut button_view), 1);
        Some(RootChrome { field, row, button })
    }

    fn install(window: &Window, state: &Rc<State>, port: u16) -> Option<()> {
        let top = fixed(1, TOP, 0xff282633)?;
        let rail = fixed(RAIL, 1, 0xffdee1e6)?;
        let anchor = panel_create(None)?;
        let body = panel_create(None)?;
        let outer = window.set_to_box_layout(Some(&BoxLayoutSettings {
            cross_axis_alignment: AxisAlignment::STRETCH,
            ..BoxLayoutSettings::default()
        }))?;
        let horizontal = BoxLayoutSettings {
            horizontal: 1,
            cross_axis_alignment: AxisAlignment::STRETCH,
            ..BoxLayoutSettings::default()
        };
        let body_layout = body.set_to_box_layout(Some(&horizontal))?;
        let mut anchor_view = View::from(&anchor);
        body.add_child_view(Some(&mut View::from(&rail)));
        body.add_child_view(Some(&mut anchor_view));
        body_layout.set_flex_for_view(Some(&mut anchor_view), 1);
        let mut body_view = View::from(&body);
        window.add_child_view(Some(&mut View::from(&top)));
        let chrome = if state.root_chrome.get() {
            let chrome = root_chrome(state, &top)?;
            window.add_child_view(Some(&mut View::from(&chrome.row)));
            Some(chrome)
        } else {
            None
        };
        window.add_child_view(Some(&mut body_view));
        outer.set_flex_for_view(Some(&mut body_view), 1);
        let deck = panel_create(None)?;
        let gutter = fixed(GUTTER, 1, 0xffcd50d8)?;
        state.widths.set([496, 496]);
        let layout = deck.set_to_box_layout(Some(&horizontal))?;
        deck.set_size(Some(&Size { width: 1000, height: 586 }));
        let overlay = window.add_overlay_view(Some(&mut View::from(&deck)), DockingMode::CUSTOM, 1)?;
        let pages = [pair_view(state, port, 0)?, pair_view(state, port, 1)?];
        let mut a = View::from(&pages[0]);
        let mut b = View::from(&pages[1]);
        deck.add_child_view(Some(&mut a));
        deck.add_child_view(Some(&mut View::from(&gutter)));
        deck.add_child_view(Some(&mut b));
        layout.set_flex_for_view(Some(&mut a), 1);
        layout.set_flex_for_view(Some(&mut b), 1);
        let mount = Mounted { window: window.clone(), overlay, body, rail, anchor, deck, gutter, pages, chrome };
        if !mount.owns_views("after first mount") {
            return None;
        }
        if state.attached.get() != [1, 1] {
            eprintln!("Overlay initial mount: expected one attach per pane, got {:?}.", state.attached.get());
            return None;
        }
        *state.mounted.borrow_mut() = Some(mount.clone());
        window.set_title(Some(&CefString::from(TITLE)));
        window.show();
        state.coordinate(window)?;
        mount.overlay.set_visible(1);
        Some(())
    }

    wrap_window_delegate! {
        struct NativeOwner { state: Rc<State>, port: u16 }
        impl ViewDelegate {}
        impl PanelDelegate {}
        impl WindowDelegate {
            fn window_runtime_style(&self) -> RuntimeStyle { RuntimeStyle::ALLOY }

            fn can_resize(&self, _window: Option<&mut Window>) -> i32 {
                1
            }

            fn initial_bounds(&self, _window: Option<&mut Window>) -> Rect {
                Rect { x: 0, y: 0, width: 1252, height: 650 }
            }

            fn on_window_created(&self, window: Option<&mut Window>) {
                if window.is_none_or(|w| install(w, &self.state, self.port).is_none()) {
                    self.state.fail("overlay mount/ownership");
                }
            }

            fn on_window_bounds_changed(&self, window: Option<&mut Window>, _bounds: Option<&Rect>) {
                if self.state.mounted.borrow().is_none() || self.state.input_closed.get() { return; }
                if window.is_none_or(|w| self.state.coordinate(w).is_none()) {
                    self.state.fail("owned overlay resize");
                }
            }

            fn can_close(&self, _window: Option<&mut Window>) -> i32 {
                if self.state.retired.get() == 3 { return 1; }
                if !self.state.input_closed.replace(true) && let Some(m) = self.state.snapshot() {
                    if let Some(chrome) = &m.chrome
                        && (CefString::from(&chrome.field.text()).to_string() != SENTINEL
                            || !self.state.chrome_row_hit.get()
                            || !self.state.field_blurred.get()
                            || chrome.field.has_focus() != 0)
                    {
                        self.state.fail("root field changed or retained focus after pane input");
                    }
                    for page in &m.pages {
                        if let Some(host) = page.browser().and_then(|b| b.host()) {
                            host.close_browser(0);
                        } else {
                            self.state.fail("missing live browser at close");
                        }
                    }
                }
                0
            }

            fn on_window_destroyed(&self, _window: Option<&mut Window>) {
                self.state.mounted.borrow_mut().take();
                self.state.did_close.set(self.state.input_closed.get() && self.state.retired.get() == 3);
                quit_message_loop();
            }
        }
    }

    wrap_browser_process_handler! {
        struct Boot { state: Rc<State>, port: u16 }
        impl BrowserProcessHandler {
            fn on_context_initialized(&self) {
                let mut owner = NativeOwner::new(Rc::clone(&self.state), self.port);
                if window_create_top_level(Some(&mut owner)).is_none() {
                    self.state.fail("no top-level window");
                    quit_message_loop();
                }
            }
        }
    }

    wrap_app! {
        struct OverlayApp { state: Rc<State>, port: u16 }
        impl App {
            fn browser_process_handler(&self) -> Option<BrowserProcessHandler> {
                Some(Boot::new(Rc::clone(&self.state), self.port))
            }
            fn on_before_command_line_processing(
                &self, _process_type: Option<&CefString>, command_line: Option<&mut CommandLine>,
            ) {
                if let Some(cmd) = command_line {
                    cmd.append_switch(Some(&CefString::from("disable-background-networking")));
                }
            }
        }
    }

    pub(super) fn run() -> Option<u8> {
        let _ = api_hash(sys::CEF_API_VERSION_LAST, 0);
        let argv: Vec<_> = env::args_os()
            .map(|arg| CString::new(arg.as_os_str().as_bytes()))
            .collect::<Result<_, _>>().ok()?;
        let mut pointers: Vec<_> = argv.iter().map(|arg| arg.as_ptr().cast_mut()).collect();
        let argc = i32::try_from(pointers.len()).ok()?;
        pointers.push(ptr::null_mut());
        let args = MainArgs { argc, argv: pointers.as_mut_ptr() };
        let child = execute_process(Some(&args), None, ptr::null_mut());
        if child >= 0 { return u8::try_from(child).ok(); }
        if child != -1 || argv.len() != 1 { return None; }
        let raw = env::var("SYMUL_TEST_SPLIT_OVERLAY_PORT").ok()?;
        let port = raw.parse::<u16>().ok()?;
        if port == 0 || port.to_string() != raw { return None; }
        let resources = PathBuf::from(env::var_os("SYMUL_CEF_RESOURCES")?).canonicalize().ok()?;
        if !resources.join("resources.pak").is_file() || !resources.join("locales").is_dir() {
            return None;
        }
        let profile = tempfile::Builder::new().prefix("symul-overlay-fixture-").tempdir().ok()?;
        let settings = Settings {
            no_sandbox: 0,
            command_line_args_disabled: 1,
            root_cache_path: CefString::from(profile.path().to_str()?),
            resources_dir_path: CefString::from(resources.to_str()?),
            locales_dir_path: CefString::from(resources.join("locales").to_str()?),
            ..Settings::default()
        };
        let state = Rc::new(State::default());
        let survivor = match env::var_os("SYMUL_TEST_SPLIT_OVERLAY_BOUNDARY") {
            None => None,
            Some(choice) if choice == "1" => Some(0),
            Some(choice) if choice == "2" => Some(1),
            _ => return None,
        };
        state.boundary_survivor.set(survivor);
        let root_chrome = match env::var_os("SYMUL_TEST_SPLIT_OVERLAY_ROOT_CHROME") {
            None => false,
            Some(choice) if choice == "1" && survivor.is_none() => true,
            _ => return None,
        };
        state.root_chrome.set(root_chrome);
        let mut app = OverlayApp::new(Rc::clone(&state), port);
        if initialize(Some(&args), Some(&settings), Some(&mut app), ptr::null_mut()) == 0 {
            return None;
        }
        run_message_loop();
        shutdown();
        if state.failed.get() || !state.did_close.get()
            || (!root_chrome && !state.crossed.get())
            || (root_chrome && (!state.chrome_projected.get() || !state.chrome_row_hit.get()))
            || (survivor.is_some() && state.client.get() != 488)
            || state.loaded.get() != 3 || state.attached.get() != [1, 1]
        {
            return None;
        }
        println!("Overlay owner: both same browsers closed, CEF shutdown returned.");
        Some(0)
    }
}

fn main() -> std::process::ExitCode {
    #[cfg(all(target_os = "linux", feature = "desktop"))]
    if let Some(code) = fixture::run() {
        return std::process::ExitCode::from(code);
    }
    eprintln!("No detached native overlay proof.");
    std::process::ExitCode::FAILURE
}
