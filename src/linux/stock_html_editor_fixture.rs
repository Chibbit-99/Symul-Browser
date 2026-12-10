use super::{Side, State};
use cef::*;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use url::form_urlencoded::byte_serialize;

const ROW_ID: i32 = 8995;
const ROW_HEIGHT: i32 = 60;
const CONTROL_FILL: u32 = 0xff35363a;

#[derive(Clone, Copy)]
pub(super) struct Plan {
    pub(super) role: &'static str,
    pub(super) theme: &'static str,
    pub(super) control: bool,
    pub(super) ime: bool,
}

impl Plan {
    fn url(self) -> String {
        let label = if self.role == "address" {
            "Address"
        } else {
            "Search Tabs"
        };
        let html = include_str!("stock-html-editor-probe.html")
            .replace("__ROLE__", self.role)
            .replace("__THEME__", self.theme)
            .replace("__LABEL__", label)
            .replace("__IME__", if self.ime { "on" } else { "off" });
        let encoded = byte_serialize(html.as_bytes())
            .collect::<String>()
            .replace('+', "%20");
        format!("data:text/html;charset=utf-8,{encoded}")
    }
}

pub(super) struct Bound {
    plan: Plan,
    view: BrowserView,
    context: RequestContext,
    url: String,
    browser: Cell<Option<i32>>,
    frame: RefCell<Option<String>>,
    pub(super) closed: Cell<bool>,
}

fn nonsharing(a: &RequestContext, b: &RequestContext) -> bool {
    a.is_same(Some(&mut b.clone())) == 0
        && b.is_same(Some(&mut a.clone())) == 0
        && a.is_sharing_with(Some(&mut b.clone())) == 0
        && b.is_sharing_with(Some(&mut a.clone())) == 0
}

impl Bound {
    pub(super) fn new(state: &Rc<State>, plan: Plan) -> Option<Self> {
        let mut context =
            request_context_create_context(Some(&RequestContextSettings::default()), None)?;
        if context.is_global() != 0
            || !CefString::from(&context.cache_path())
                .to_string()
                .is_empty()
            || !nonsharing(&context, &request_context_get_global_context()?)
        {
            return None;
        }
        let url = plan.url();
        let mut delegate = HtmlView::new();
        let mut client = HtmlClient::new(
            Rc::downgrade(state),
            url.clone(),
            Arc::new(AtomicBool::new(false)),
        );
        let view = browser_view_create(
            Some(&mut client),
            Some(&CefString::from(url.as_str())),
            Some(&BrowserSettings::default()),
            None,
            Some(&mut context),
            Some(&mut delegate),
        )?;
        view.set_id(ROW_ID);
        Some(Self {
            plan,
            view,
            context,
            url,
            browser: Cell::new(None),
            frame: RefCell::new(None),
            closed: Cell::new(false),
        })
    }

    pub(super) fn row(&self) -> View {
        View::from(&self.view)
    }
}

pub(super) fn spacer(state: &Rc<State>) -> Option<View> {
    let mut delegate = Spacer::new(Rc::downgrade(state));
    let panel = panel_create(Some(&mut delegate))?;
    panel.set_id(ROW_ID);
    panel.set_background_color(CONTROL_FILL);
    Some(View::from(&panel))
}

fn observe(state: &State, browser: &mut Browser, title: &CefString) -> Option<()> {
    if currently_on(ThreadId::UI) == 0 || browser.is_valid() == 0 || browser.identifier() <= 0 {
        return None;
    }
    let title = title.to_string();
    let mut parts = title.split(':');
    let [kind, role, theme, focus, draft, a, b, colors, css_width] =
        std::array::from_fn(|_| parts.next().unwrap_or(""));
    if kind != "SymulHtmlProbe"
        || !matches!(focus, "field" | "anchor" | "other" | "inactive")
        || !matches!(
            draft,
            "empty" | "ascii" | "replacement" | "unicode" | "other"
        )
        || !matches!(colors, "normal" | "forced")
        || a.parse::<u8>().ok().filter(|v| *v <= 32)?.to_string() != a
        || b.parse::<u8>().ok().filter(|v| *v <= 32)?.to_string() != b
    {
        return None;
    }
    let css_width = css_width.parse::<i32>().ok()?;
    let tail: Vec<_> = parts.collect();
    let mounts = state.mounts.borrow();
    let mount = mounts
        .iter()
        .find(|m| m.side == Side::Probe && !m.window_destroyed)?;
    let aux = mount.alternate.as_ref()?;
    if aux.closed.get() || (role, theme) != (aux.plan.role, aux.plan.theme) {
        return None;
    }
    let ime = if aux.plan.ime {
        let [
            starts,
            updates,
            ends,
            inputs,
            active,
            actions,
            preedit,
            result,
            value,
        ] = tail.as_slice()
        else {
            return None;
        };
        if [starts, updates, ends, inputs, actions]
            .iter()
            .any(|number| {
                number
                    .parse::<u16>()
                    .ok()
                    .filter(|value| *value <= 500)
                    .is_none_or(|value| value.to_string() != **number)
            })
            || !matches!(*active, "0" | "1")
            || [preedit, result, value].iter().any(|kind| {
                !matches!(
                    **kind,
                    "none" | "empty" | "kana-a" | "kana-i" | "hex-a" | "hex-i" | "other"
                )
            })
        {
            return None;
        }
        Some(tail.join(" "))
    } else if tail.is_empty() {
        None
    } else {
        return None;
    };
    let mut owned = aux.view.browser()?;
    let frame = browser.main_frame()?;
    let frame_id = CefString::from(&frame.identifier()).to_string();
    let mapped = browser_view_get_for_browser(Some(&mut *browser))?;
    let registered = mount.window.view_for_id(ROW_ID)?.as_browser_view()?;
    let actual = browser.host()?.request_context()?;
    let normal = mount.view.browser()?.host()?.request_context()?;
    if browser.is_same(Some(&mut owned)) == 0
        || mapped.is_same(Some(&mut View::from(&aux.view))) == 0
        || registered.is_same(Some(&mut View::from(&aux.view))) == 0
        || mount.view.is_same(Some(&mut View::from(&aux.view))) != 0
        || aux.view.is_attached() == 0
        || frame.is_main() == 0
        || frame.is_valid() == 0
        || frame_id.is_empty()
        || CefString::from(&frame.url()).to_string() != aux.url
        || actual.is_global() != 0
        || actual.is_same(Some(&mut aux.context.clone())) == 0
        || !nonsharing(&actual, &normal)
        || !CefString::from(&actual.cache_path()).to_string().is_empty()
        || aux
            .browser
            .get()
            .is_some_and(|id| id != browser.identifier())
        || aux
            .frame
            .borrow()
            .as_ref()
            .is_some_and(|id| id != &frame_id)
    {
        return None;
    }
    let client = mount.window.client_area_bounds_in_screen();
    let row = aux.view.bounds_in_screen();
    let x = row.x - client.x;
    let y = row.y - client.y;
    if (x, row.height) != (12, ROW_HEIGHT)
        || !(64..180).contains(&y)
        || row.width != client.width - 24
        || y + row.height >= client.height
        || css_width != row.width
    {
        // Ignore legitimate early title/layout races, never report their input state.
        return Some(());
    }
    let first_receipt = aux.browser.get().is_none();
    aux.browser.set(Some(browser.identifier()));
    *aux.frame.borrow_mut() = Some(frame_id);
    let enable_native_ax = aux.plan.ime && first_receipt;
    drop(mounts);
    if enable_native_ax {
        browser.host()?.set_accessibility_state(cef::State::ENABLED);
    }
    if let Some(ime) = ime {
        println!("PALETTE_IME {role} {theme} {focus} {ime}");
    }
    println!(
        "PALETTE_HTML {role} {theme} {focus} {draft} {a} {b} {colors} {x} {y} {} {}",
        row.width, row.height
    );
    Some(())
}

wrap_panel_delegate! {
    struct Spacer { state: Weak<State> }
    impl ViewDelegate {
        fn on_theme_changed(&self, view: Option<&mut View>) {
            // CEF clears the pre-attachment background on this very View.
            // Restore only the synthetic control, never the window/provider.
            if self.state.upgrade().is_some_and(|state| state.html_plan.is_some_and(|plan| plan.control))
                && let Some(panel) = view.and_then(|view| view.as_panel())
                && panel.id() == ROW_ID
            {
                panel.set_background_color(CONTROL_FILL);
            }
        }

        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: 400, height: ROW_HEIGHT }
        }

        fn on_layout_changed(&self, view: Option<&mut View>, _bounds: Option<&Rect>) {
            let (Some(state), Some(view)) = (self.state.upgrade(), view) else { return };
            let Some(window) = view.window() else { return };
            let mounts = state.mounts.borrow();
            let Some(mount) = mounts.iter().find(|m| m.side == Side::Probe && !m.window_destroyed)
            else { return };
            if window.is_same(Some(&mut View::from(&mount.window))) == 0
                || !window.view_for_id(ROW_ID).is_some_and(|mut owned| view.is_same(Some(&mut owned)) != 0)
            {
                return;
            }
            let client = window.client_area_bounds_in_screen();
            let row = view.bounds_in_screen();
            let (x, y) = (row.x - client.x, row.y - client.y);
            if (x, row.height) == (12, ROW_HEIGHT) && (64..180).contains(&y)
                && row.width > 0 && row.width == client.width - 24 && y + row.height < client.height
            {
                println!("PALETTE_HTML_CONTROL {x} {y} {} {}", row.width, row.height);
            }
        }
    }
    impl PanelDelegate {}
}

wrap_browser_view_delegate! {
    struct HtmlView {}
    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: 400, height: ROW_HEIGHT }
        }
    }
    impl BrowserViewDelegate {
        fn browser_runtime_style(&self) -> RuntimeStyle { RuntimeStyle::ALLOY }
    }
}

wrap_client! {
    struct HtmlClient { state: Weak<State>, url: String, opened: Arc<AtomicBool> }
    impl Client {
        fn display_handler(&self) -> Option<DisplayHandler> {
            Some(HtmlTitle::new(self.state.clone()))
        }
        fn life_span_handler(&self) -> Option<LifeSpanHandler> {
            Some(HtmlClose::new(self.state.clone()))
        }
        fn request_handler(&self) -> Option<RequestHandler> {
            Some(HtmlRequests::new(self.url.clone(), self.opened.clone()))
        }
        fn download_handler(&self) -> Option<DownloadHandler> {
            Some(NoDownload::new())
        }
    }
}

wrap_download_handler! {
    struct NoDownload {}
    impl DownloadHandler {
        fn can_download(
            &self,
            _browser: Option<&mut Browser>,
            _url: Option<&CefString>,
            _request_method: Option<&CefString>,
        ) -> i32 { 0 }
        fn on_before_download(
            &self,
            _browser: Option<&mut Browser>,
            _download_item: Option<&mut DownloadItem>,
            _suggested_name: Option<&CefString>,
            _callback: Option<&mut BeforeDownloadCallback>,
        ) -> i32 { 1 }
    }
}

wrap_display_handler! {
    struct HtmlTitle { state: Weak<State> }
    impl DisplayHandler {
        fn on_title_change(&self, browser: Option<&mut Browser>, title: Option<&CefString>) {
            let (Some(state), Some(browser), Some(title)) = (self.state.upgrade(), browser, title) else {
                return;
            };
            if title.to_string().starts_with("SymulHtmlProbe:")
                && title.to_string() != "SymulHtmlProbe:uninitialized"
                && observe(&state, browser, title).is_none()
            {
                state.reject("wrong stock HTML editor frame/context receipt");
            }
        }
    }
}

wrap_life_span_handler! {
    struct HtmlClose { state: Weak<State> }
    impl LifeSpanHandler {
        fn on_before_popup(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            _popup_id: i32,
            _target_url: Option<&CefString>,
            _target_frame_name: Option<&CefString>,
            _target_disposition: WindowOpenDisposition,
            _user_gesture: i32,
            _popup_features: Option<&PopupFeatures>,
            _window_info: Option<&mut WindowInfo>,
            _client: Option<&mut Option<Client>>,
            _settings: Option<&mut BrowserSettings>,
            _extra_info: Option<&mut Option<DictionaryValue>>,
            _no_javascript_access: Option<&mut i32>,
        ) -> i32 { 1 }

        fn on_before_close(&self, browser: Option<&mut Browser>) {
            let Some(state) = self.state.upgrade() else { return };
            let id = browser.map(|browser| browser.identifier());
            let retired = state.mounts.borrow().iter().find(|m| m.side == Side::Probe)
                .and_then(|m| m.alternate.as_ref())
                .is_some_and(|aux| id.is_some() && id == aux.browser.get() && !aux.closed.replace(true));
            if retired {
                println!("PALETTE_HTML_CLOSED");
                state.queue_drain();
            } else {
                state.reject("wrong stock HTML editor browser close");
            }
        }
    }
}

wrap_request_handler! {
    struct HtmlRequests { url: String, opened: Arc<AtomicBool> }

    impl RequestHandler {
        fn on_before_browse(
            &self,
            _browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            request: Option<&mut Request>,
            _user_gesture: i32,
            is_redirect: i32,
        ) -> i32 {
            i32::from(!(is_redirect == 0
                && frame.is_some_and(|f| f.is_main() != 0)
                && request.is_some_and(|r| allowed(r, &self.url))
                && !self.opened.swap(true, Ordering::AcqRel)))
        }

        fn resource_request_handler(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            _request: Option<&mut Request>,
            is_navigation: i32,
            is_download: i32,
            _request_initiator: Option<&CefString>,
            _disable_default_handling: Option<&mut i32>,
        ) -> Option<ResourceRequestHandler> {
            Some(HtmlResource::new(self.url.clone(), is_navigation != 0 && is_download == 0))
        }
    }
}

fn allowed(request: &Request, url: &str) -> bool {
    CefString::from(&request.method()).to_string() == "GET"
        && CefString::from(&request.url()).to_string() == url
}

wrap_resource_request_handler! {
    struct HtmlResource { url: String, initial: bool }
    impl ResourceRequestHandler {
        fn on_before_resource_load(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            request: Option<&mut Request>,
            _callback: Option<&mut Callback>,
        ) -> ReturnValue {
            if self.initial && request.is_some_and(|r| allowed(r, &self.url)) {
                ReturnValue::CONTINUE
            } else {
                ReturnValue::CANCEL
            }
        }
    }
}
