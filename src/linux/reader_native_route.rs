//! Experimental dedicated Reader client: no ordinary browsing fallback.
use std::{
    fmt::Write,
    num::NonZeroU64,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use cef::{wrapper::stream_resource_handler::StreamResourceHandler, *};
use symul_content_primitives::reader_view::{
    READER_ROUTE, ReaderDocument, ReaderGrant, ReaderRequest, ReaderResponse, ReaderTicket,
    ReaderViewer,
};

const SCHEME: &str = "symul-reader";
const HOST: &str = "view";

pub(super) fn register_scheme(registrar: Option<&mut SchemeRegistrar>) -> bool {
    registrar.is_some_and(|registrar| {
        registrar.add_custom_scheme(
            Some(&CefString::from(SCHEME)),
            sys::cef_scheme_options_t::CEF_SCHEME_OPTION_STANDARD as i32
                | sys::cef_scheme_options_t::CEF_SCHEME_OPTION_DISPLAY_ISOLATED as i32,
        ) != 0
    })
}

pub(super) fn register_deny_factory(context: &RequestContext) -> bool {
    let mut factory = DenyScheme::new();
    context.register_scheme_handler_factory(
        Some(&CefString::from(SCHEME)),
        Some(&CefString::from(HOST)),
        Some(&mut factory),
    ) != 0
}

wrap_scheme_handler_factory! {
    struct DenyScheme {}
    impl SchemeHandlerFactory {
        fn create(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            _scheme_name: Option<&CefString>,
            _request: Option<&mut Request>,
        ) -> Option<ResourceHandler> {
            Some(DenyResource::new())
        }
    }
}

wrap_resource_handler! {
    struct DenyResource {}
    impl ResourceHandler {
        fn open(
            &self,
            _request: Option<&mut Request>,
            handle_request: Option<&mut i32>,
            _callback: Option<&mut Callback>,
        ) -> i32 {
            if let Some(handle_request) = handle_request {
                *handle_request = 1;
            }
            0
        }
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum State {
    Idle,
    Issued,
    UiAccepted,
    Bound(NonZeroU64),
    Sent,
    Closed,
}

struct Pending {
    viewer: ReaderViewer,
    exact_url: String,
    io_frame: Option<String>,
    expires: Instant,
    document: ReaderDocument,
}

#[derive(Clone, Copy, Default)]
pub(super) struct Denials {
    pub(super) reader: u8,
    pub(super) http: u8,
}

struct GateState {
    state: State,
    pending: Option<Pending>,
    denials: Denials,
}

impl GateState {
    fn expire(&mut self) {
        if self
            .pending
            .as_ref()
            .is_some_and(|pending| Instant::now() >= pending.expires)
        {
            self.state = State::Closed;
            self.pending = None;
        }
    }
}

/// Only the native owner uses issue. Callbacks from either thread receive
/// immutable CEF IDs and a mutex protecting at most one pending document.
pub(super) struct ReaderGate(Mutex<GateState>);

impl ReaderGate {
    pub(super) fn fresh() -> Arc<Self> {
        Arc::new(Self(Mutex::new(GateState {
            state: State::Idle,
            pending: None,
            denials: Denials::default(),
        })))
    }

    /// Called once on the browser UI thread, after the owner verifies the
    /// isolated context and real mounted main BrowserView. Never pass this
    /// path to a renderer, an unrelated browser, or a general address route.
    pub(super) fn issue(
        &self,
        viewer: ReaderViewer,
        nonce: [u8; 16],
        document: ReaderDocument,
    ) -> Option<String> {
        if currently_on(ThreadId::UI) == 0 || nonce == [0; 16] {
            return None;
        }
        let mut state = self.0.lock().ok()?;
        if state.state != State::Idle {
            return None;
        }
        let mut exact_url = String::with_capacity(READER_ROUTE.len() + 33);
        exact_url.push_str(READER_ROUTE);
        exact_url.push('/');
        for octet in nonce {
            write!(exact_url, "{octet:02x}").ok()?;
        }
        state.pending = Some(Pending {
            viewer,
            exact_url: exact_url.clone(),
            io_frame: None,
            expires: Instant::now().checked_add(Duration::from_secs(30))?,
            document,
        });
        state.state = State::Issued;
        Some(exact_url)
    }

    pub(super) fn close(&self) {
        if let Ok(mut state) = self.0.lock() {
            state.state = State::Closed;
            state.pending = None;
        }
    }

    pub(super) fn receipt(&self) -> Option<(bool, Denials)> {
        let state = self.0.lock().ok()?;
        Some((state.state == State::Sent, state.denials))
    }

    fn invalidate_pending(&self) {
        if let Ok(mut state) = self.0.lock()
            && matches!(
                state.state,
                State::Issued | State::UiAccepted | State::Bound(_)
            )
        {
            state.state = State::Closed;
            state.pending = None;
        }
    }

    fn approve_ui(&self, browser: BrowserFacts, request: &Request, redirect: bool) -> bool {
        let Ok(mut state) = self.0.lock() else {
            return false;
        };
        state.expire();
        let url = bounded(request.url(), 128);
        // Automatic initial blank is inert. Never allow it after issuing a
        // Reader navigation, where it would supersede the pending owner.
        if state.state == State::Idle
            && url.as_deref() == Some("about:blank")
            && !redirect
            && browser.main
            && is_get(request)
        {
            return true;
        }
        // The pinned CEF transition wrapper uses a rustified C enum even
        // for ORed flags. Never retrieve that field. The authority comes
        // from the native-only exact URL issuance and the Reader owner.
        if state.state == State::Issued
            && !redirect
            && browser.main
            && is_get(request)
            && state.pending.as_ref().is_some_and(|pending| {
                pending.viewer.browser.get() == browser.id
                    && url.as_deref() == Some(pending.exact_url.as_str())
            })
        {
            state.state = State::UiAccepted;
            return true;
        }
        if url
            .as_deref()
            .is_some_and(|url| url.starts_with(READER_ROUTE))
        {
            state.denials.reader = state.denials.reader.saturating_add(1);
        } else if url.as_deref().is_some_and(|url| url.starts_with("http://")) {
            state.denials.http = state.denials.http.saturating_add(1);
        }
        if matches!(
            state.state,
            State::Issued | State::UiAccepted | State::Bound(_)
        ) {
            state.state = State::Closed;
            state.pending = None;
        }
        false
    }

    fn bind_io(
        &self,
        browser: BrowserFacts,
        request: &Request,
        is_navigation: i32,
        is_download: i32,
    ) -> Option<NonZeroU64> {
        let id = NonZeroU64::new(request.identifier())?;
        let mut state = self.0.lock().ok()?;
        state.expire();
        if state.state != State::UiAccepted
            || is_navigation == 0
            || is_download != 0
            || !browser.main
            || !is_get(request)
            || !state.pending.as_ref().is_some_and(|pending| {
                pending.viewer.browser.get() == browser.id && exact_url(request, &pending.exact_url)
            })
        {
            return None;
        }
        state.pending.as_mut()?.io_frame = Some(browser.frame);
        state.state = State::Bound(id);
        Some(id)
    }

    fn still_bound(&self, id: NonZeroU64, browser: BrowserFacts, request: &Request) -> bool {
        self.0.lock().is_ok_and(|mut state| {
            state.expire();
            state.state == State::Bound(id)
                && browser.main
                && request.identifier() == id.get()
                && is_get(request)
                && state.pending.as_ref().is_some_and(|pending| {
                    pending.viewer.browser.get() == browser.id
                        && pending.io_frame.as_deref() == Some(browser.frame.as_str())
                        && exact_url(request, &pending.exact_url)
                })
        })
    }

    fn take(
        &self,
        id: NonZeroU64,
        browser: BrowserFacts,
        request: &Request,
    ) -> Option<ReaderResponse> {
        let mut state = self.0.lock().ok()?;
        state.expire();
        if state.state != State::Bound(id)
            || !browser.main
            || request.identifier() != id.get()
            || !is_get(request)
            || !state.pending.as_ref().is_some_and(|pending| {
                pending.viewer.browser.get() == browser.id
                    && pending.io_frame.as_deref() == Some(browser.frame.as_str())
                    && exact_url(request, &pending.exact_url)
            })
        {
            state.state = State::Closed;
            state.pending = None;
            return None;
        }
        let pending = state.pending.take()?;
        let ticket = ReaderTicket {
            viewer: pending.viewer,
            request: id,
        };
        let mut grant = ReaderGrant::new(ticket, pending.document);
        let response = grant
            .take(&ReaderRequest {
                ticket,
                target: READER_ROUTE,
                method: "GET",
                main_frame: true,
                navigation: true,
                download: false,
                redirect: false,
            })
            .ok()?;
        state.state = State::Sent;
        Some(response)
    }
}

fn bounded(value: CefStringUserfree, limit: usize) -> Option<String> {
    let borrowed: Option<&sys::cef_string_utf16_t> = (&value).into();
    if borrowed?.length > limit {
        return None;
    }
    let value = CefString::from(&value);
    String::from_utf16(value.as_slice()?).ok()
}

fn is_get(request: &Request) -> bool {
    bounded(request.method(), 3).as_deref() == Some("GET")
}

fn exact_url(request: &Request, expected: &str) -> bool {
    bounded(request.url(), 128).as_deref() == Some(expected)
}

struct BrowserFacts {
    id: u64,
    main: bool,
    frame: String,
}

fn facts(browser: Option<&mut Browser>, frame: Option<&mut Frame>) -> Option<BrowserFacts> {
    let browser = browser.filter(|browser| browser.is_valid() != 0)?;
    let frame = frame.filter(|frame| frame.is_valid() != 0)?;
    let actual = frame.browser().filter(|actual| actual.is_valid() != 0)?;
    let mut actual = actual;
    (browser.is_same(Some(&mut actual)) != 0).then_some(BrowserFacts {
        id: u64::try_from(browser.identifier()).ok()?,
        main: frame.is_main() != 0,
        frame: bounded(frame.identifier(), 128)?,
    })
}

pub(super) fn request_handler(gate: Arc<ReaderGate>) -> RequestHandler {
    StrictRequest::new(gate)
}

wrap_request_handler! {
    struct StrictRequest {
        gate: Arc<ReaderGate>,
    }
    impl RequestHandler {
        fn on_before_browse(
            &self,
            browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            request: Option<&mut Request>,
            _user_gesture: i32,
            is_redirect: i32,
        ) -> i32 {
            // No UI request identifier is available in locked CEF.
            if currently_on(ThreadId::UI) != 0
                && let Some((browser, request)) = facts(browser, frame).zip(request)
            {
                return i32::from(!self.gate.approve_ui(browser, request, is_redirect != 0));
            }
            self.gate.invalidate_pending();
            1
        }

        fn on_open_urlfrom_tab(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            _target_url: Option<&CefString>,
            _target_disposition: WindowOpenDisposition,
            _user_gesture: i32,
        ) -> i32 { 1 }

        fn resource_request_handler(
            &self,
            browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            request: Option<&mut Request>,
            is_navigation: i32,
            is_download: i32,
            _request_initiator: Option<&CefString>,
            disable_default_handling: Option<&mut i32>,
        ) -> Option<ResourceRequestHandler> {
            let id = disable_default_handling.and_then(|disable_default_handling| {
                *disable_default_handling = 1;
                if currently_on(ThreadId::IO) == 0 {
                    return None;
                }
                facts(browser, frame).zip(request).and_then(|(browser, request)| {
                    self.gate.bind_io(browser, request, is_navigation, is_download)
                })
            });
            // Return a cancelling handler even if CEF omitted the out parameter.
            Some(StrictResource::new(self.gate.clone(), id))
        }
    }
}

wrap_resource_request_handler! {
    struct StrictResource {
        gate: Arc<ReaderGate>,
        id: Option<NonZeroU64>,
    }
    impl ResourceRequestHandler {
        fn cookie_access_filter(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            _request: Option<&mut Request>,
        ) -> Option<CookieAccessFilter> {
            Some(DenyCookies::new())
        }

        fn on_before_resource_load(
            &self,
            browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            request: Option<&mut Request>,
            _callback: Option<&mut Callback>,
        ) -> ReturnValue {
            if currently_on(ThreadId::IO) != 0
                && self.id.zip(facts(browser, frame)).zip(request).is_some_and(|((id, browser), request)| {
                    self.gate.still_bound(id, browser, request)
                })
            {
                ReturnValue::CONTINUE
            } else {
                ReturnValue::CANCEL
            }
        }

        fn resource_handler(
            &self,
            browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            request: Option<&mut Request>,
        ) -> Option<ResourceHandler> {
            let result = self.id.zip(facts(browser, frame)).zip(request).and_then(|((id, browser), request)| {
                if currently_on(ThreadId::IO) == 0 { return None; }
                self.gate.take(id, browser, request)
            }).and_then(in_memory_response);
            Some(result.unwrap_or_else(DenyResource::new))
        }

        fn on_resource_redirect(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            _request: Option<&mut Request>,
            _response: Option<&mut Response>,
            _new_url: Option<&mut CefString>,
        ) {
            self.gate.close();
        }

        fn on_protocol_execution(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            _request: Option<&mut Request>,
            allow_os_execution: Option<&mut i32>,
        ) {
            if let Some(allow_os_execution) = allow_os_execution {
                *allow_os_execution = 0;
            }
        }
    }
}

wrap_cookie_access_filter! {
    struct DenyCookies {}
    impl CookieAccessFilter {
        fn can_send_cookie(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            _request: Option<&mut Request>,
            _cookie: Option<&Cookie>,
        ) -> i32 { 0 }

        fn can_save_cookie(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            _request: Option<&mut Request>,
            _response: Option<&mut Response>,
            _cookie: Option<&Cookie>,
        ) -> i32 { 0 }
    }
}

fn in_memory_response(response: ReaderResponse) -> Option<ResourceHandler> {
    let mut headers = CefStringMultimap::new();
    for (key, value) in response.headers() {
        if !headers.append(key, value) {
            return None;
        }
    }
    let mut body = response.body().to_vec();
    // CEF 158 CefBytesReader::SetData copies this slice during the factory
    // call. No Rust pointer or source lifetime is retained by the stream.
    let stream = stream_reader_create_for_data(body.as_mut_ptr(), body.len())?;
    Some(StreamResourceHandler::new(
        200,
        "OK".to_owned(),
        "text/html".to_owned(),
        Some(headers),
        Some(stream),
    ))
}
