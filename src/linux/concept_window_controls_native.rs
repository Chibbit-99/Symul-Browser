//! Nonshipping caption host adapter for the exact synthetic Linux fixture.

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    env, fs,
    io::{self, Write},
    os::unix::fs::MetadataExt,
    path::PathBuf,
    rc::{Rc, Weak},
};

use cef::*;
use symul_chrome::TabId;

use super::{Tabs, WindowOwner, concept_window_controls::ConceptWindowControls};

const KEYS: [&str; 3] = [
    "SYMUL_TEST_CAPTION_MODE",
    "SYMUL_TEST_CAPTION_PORT",
    "SYMUL_TEST_CAPTION_WITNESS",
];

#[derive(Clone)]
struct Config {
    mode: Mode,
    destination: String,
    directory: PathBuf,
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Mode {
    Decorated,
    Frameless,
}

struct Caption {
    owner: Weak<WindowOwner>,
    row: Panel,
    gutter: Panel,
    controls: ConceptWindowControls,
    queued: Cell<bool>,
    modal: Cell<bool>,
}

thread_local! {
    static CONFIG: RefCell<Option<Config>> = const { RefCell::new(None) };
    static CAPTIONS: RefCell<HashMap<i32, Rc<Caption>>> = RefCell::new(HashMap::new());
}

fn config() -> Option<Config> {
    CONFIG.with(|state| state.borrow().clone())
}

fn enabled() -> bool {
    CONFIG.with(|state| state.borrow().is_some())
}

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, "invalid caption fixture")
}

pub(super) fn prepare_primary() -> io::Result<Option<String>> {
    let values = KEYS.map(env::var_os);
    if values.iter().all(Option::is_none) {
        return Ok(None);
    }
    if env::args_os().count() != 1
        || config().is_some()
        || env::vars_os().any(|(key, _)| {
            key.to_str().is_some_and(|key| {
                key.starts_with("SYMUL_TEST_") && !KEYS.contains(&key)
            })
        })
    {
        return Err(invalid());
    }
    let [Some(mode), Some(port), Some(directory)] = values else {
        return Err(invalid());
    };
    let (mode, name) = match mode.to_str() {
        Some("decorated") => (Mode::Decorated, "decorated"),
        Some("frameless") => (Mode::Frameless, "frameless"),
        _ => return Err(invalid()),
    };
    let port = port
        .to_str()
        .filter(|s| !s.is_empty() && s.len() <= 5 && s.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|s| s.parse::<u16>().ok())
        .filter(|value| *value > 0)
        .ok_or_else(invalid)?;
    let directory = PathBuf::from(directory);
    let scratch = PathBuf::from(env::var_os("TMPDIR").ok_or_else(invalid)?);
    if !scratch.is_absolute()
        || directory != scratch.join(name)
        || scratch.canonicalize()? != scratch
        || directory.canonicalize()? != directory
    {
        return Err(invalid());
    }
    let uid = fs::metadata("/proc/self")?.uid();
    for path in [&scratch, &directory] {
        let md = fs::symlink_metadata(path)?;
        if !md.is_dir() || md.uid() != uid || md.mode() & 0o077 != 0 {
            return Err(invalid());
        }
    }
    let destination = format!("http://127.0.0.1:{port}/caption");
    CONFIG.with(|slot| {
        slot.replace(Some(Config {
            mode,
            destination: destination.clone(),
            directory,
        }));
    });
    Ok(Some(destination))
}

pub(super) fn frameless(owner: &WindowOwner) -> bool {
    owner.is_normal() && config().is_some_and(|config| config.mode == Mode::Frameless)
}

pub(super) fn attach(window: &Window, owner: &Rc<WindowOwner>) -> bool {
    if !frameless(owner) {
        return true;
    }
    build(window, owner).is_some()
}

fn build(window: &Window, owner: &Rc<WindowOwner>) -> Option<()> {
    if !owner.owns(window) || CAPTIONS.with(|rows| rows.borrow().contains_key(&window.id())) {
        return None;
    }
    let mut delegate = RowDelegate::new();
    let row = panel_create(Some(&mut delegate))?;
    let layout = row.set_to_box_layout(Some(&BoxLayoutSettings {
        horizontal: 1,
        between_child_spacing: 4,
        inside_border_insets: Insets {
            top: 0,
            left: 8,
            bottom: 0,
            right: 8,
        },
        cross_axis_alignment: AxisAlignment::CENTER,
        ..BoxLayoutSettings::default()
    }))?;
    let label = label_button_create(None, Some(&CefString::from("Symul")))?;
    label.set_enabled(0);
    label.set_focusable(0);
    row.add_child_view(Some(&mut View::from(&label)));

    let mut delegate = GutterDelegate::new();
    let gutter = panel_create(Some(&mut delegate))?;
    let mut gutter_view = View::from(&gutter);
    row.add_child_view(Some(&mut gutter_view));
    layout.set_flex_for_view(Some(&mut gutter_view), 1);
    let controls = ConceptWindowControls::build(owner)?;
    row.add_child_view(Some(&mut controls.view()));
    // On the frozen stock source this is the only title row. Never wire it
    // into the later product rail's automatic wide titlebar.
    window.add_child_view_at(Some(&mut View::from(&row)), 0);
    CAPTIONS.with(|rows| {
        rows.borrow_mut().insert(
            window.id(),
            Rc::new(Caption {
                owner: Rc::downgrade(owner),
                row,
                gutter,
                controls,
                queued: Cell::new(false),
                modal: Cell::new(false),
            }),
        );
    });
    Some(())
}

fn caption(window: &Window) -> Option<Rc<Caption>> {
    if currently_on(ThreadId::UI) == 0 || window.is_valid() == 0 {
        return None;
    }
    let row = CAPTIONS.with(|rows| rows.borrow().get(&window.id()).cloned())?;
    row.owner.upgrade()?.owns(window).then_some(row)
}

pub(super) fn clear_drag(window: &Window) {
    if enabled() && let Some(row) = caption(window) {
        row.controls.clear_drag(window);
    }
}

pub(super) fn refresh(window: &Window) {
    if !enabled() {
        return;
    }
    let Some(row) = caption(window) else { return };
    row.controls.clear_drag(window);
    if !row.queued.replace(true) {
        let mut task = CaptionRefresh::new(Rc::downgrade(&row));
        if post_task(ThreadId::UI, Some(&mut task)) == 0 {
            row.queued.set(false);
        }
    }
}

pub(super) fn detach(window: &Window) {
    // CEF is already destroying this window. Drop our refs without further
    // native calls or actions, and let the existing teardown finish exactly once.
    if enabled() {
        CAPTIONS.with(|rows| {
            rows.borrow_mut().remove(&window.id());
        });
    }
}

wrap_panel_delegate! {
    struct RowDelegate {}
    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: 320, height: 36 }
        }

        fn on_layout_changed(&self, view: Option<&mut View>, _bounds: Option<&Rect>) {
            if let Some(window) = view.and_then(|view| view.window()) {
                refresh(&window);
            }
        }
    }
    impl PanelDelegate {}
}

wrap_panel_delegate! {
    struct GutterDelegate {}
    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: 24, height: 24 }
        }
    }
    impl PanelDelegate {}
}

wrap_task! {
    struct CaptionRefresh {
        caption: Weak<Caption>,
    }

    impl Task {
        fn execute(&self) {
            let Some(row) = self.caption.upgrade() else { return };
            row.queued.set(false);
            let Some(window) = row.row.window() else { return };
            if window.is_closed() != 0 || caption(&window).is_none() {
                return;
            }
            row.controls.refresh(&window);
            row.controls.sync_caption_drag(
                &window,
                &row.row,
                &View::from(&row.gutter),
                row.modal.get() || window.is_active() == 0,
            );
            if let Some(config) = config() {
                let _ = record(&config, &window, &row);
            }
        }
    }
}

fn rect(view: &View) -> Option<[i32; 4]> {
    if view.is_drawn() == 0 {
        return None;
    }
    let mut point = Point { x: 0, y: 0 };
    if view.convert_point_to_window(Some(&mut point)) == 0 {
        return None;
    }
    let size = view.size();
    if size.width <= 0 || size.height <= 0 {
        return None;
    }
    Some([point.x, point.y, size.width, size.height])
}

fn record(config: &Config, window: &Window, row: &Caption) -> Option<()> {
    let bounds = window.client_area_bounds_in_screen();
    let title = rect(&View::from(&row.row))?;
    let gutter = rect(&View::from(&row.gutter))?;
    let controls = row.controls.view().as_panel()?;
    let minimize = rect(&controls.child_view_at(0)?)?;
    let maximize = rect(&controls.child_view_at(1)?)?;
    let close = rect(&controls.child_view_at(2)?)?;
    let xid = window.window_handle();
    if xid == 0 || title[0] != 0 || title[1] != 0 || title[2] != bounds.width {
        return None;
    }
    let mut out = tempfile::NamedTempFile::new_in(&config.directory).ok()?;
    writeln!(
        out,
        "{{\"mode\":\"frameless\",\"xid\":{xid},\"width\":{},\"height\":{},\"top\":{},\
         \"views\":{{\"minimize\":{minimize:?},\"maximize\":{maximize:?},\
         \"close\":{close:?},\"gutter\":{gutter:?}}}}}",
        bounds.width,
        bounds.height,
        title[3],
    )
    .ok()?;
    out.persist(config.directory.join(format!("{xid}.caption")))
        .ok()?;
    Some(())
}

pub(super) fn dialog_handler(tabs: Weak<Tabs>, tab: TabId) -> Option<JsdialogHandler> {
    config().map(|_| ObserveDialog::new(tabs, tab))
}

fn owned_dialog(tabs: &Weak<Tabs>, tab: TabId, browser: &Browser) -> Option<(Config, Window)> {
    let config = config()?;
    let tabs = tabs.upgrade()?;
    if !tabs.is_active(tab) || browser.is_valid() == 0 {
        return None;
    }
    let (window, id) = tabs.normal_window_source()?;
    let mut attached = window
        .view_for_id(super::navigation::ACTIVE_VIEW_ID)?
        .as_browser_view()?
        .browser()?;
    if id != browser.identifier() || browser.is_same(Some(&mut attached)) == 0 {
        return None;
    }
    let frame = browser.main_frame()?;
    if frame.is_valid() == 0 || frame.is_main() == 0
        || CefString::from(&frame.url()).to_string() != config.destination
    {
        return None;
    }
    Some((config, window))
}

wrap_jsdialog_handler! {
    struct ObserveDialog {
        tabs: Weak<Tabs>,
        tab: TabId,
    }

    impl JsdialogHandler {
        fn on_before_unload_dialog(
            &self,
            browser: Option<&mut Browser>,
            _message_text: Option<&CefString>,
            is_reload: i32,
            _callback: Option<&mut JsdialogCallback>,
        ) -> i32 {
            if is_reload == 0
                && let Some((config, window)) =
                    browser.and_then(|browser| owned_dialog(&self.tabs, self.tab, browser))
            {
                if let Some(row) = caption(&window) {
                    row.modal.set(true);
                    row.controls.clear_drag(&window);
                }
                let xid = window.window_handle();
                if xid != 0
                    && let Ok(mut file) = fs::OpenOptions::new()
                        .create_new(true)
                        .write(true)
                        .open(config.directory.join(format!("{xid}.beforeunload")))
                {
                    let _ = writeln!(file, "{xid} beforeunload");
                }
            }
            // CEF owns dialog display and the reply. This never uses callback.
            0
        }

        fn on_dialog_closed(&self, browser: Option<&mut Browser>) {
            if let Some((_, window)) =
                browser.and_then(|browser| owned_dialog(&self.tabs, self.tab, browser))
                && let Some(row) = caption(&window)
            {
                row.modal.set(false);
                refresh(&window);
            }
        }
    }
}
