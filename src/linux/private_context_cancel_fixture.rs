//! Dedicated native witness for explicit pre-install context cancellation.
//! This is not a private window implementation or a source-close-before-init test.

use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
};

use cef::*;

use super::{Tabs, app_menu, window_lifetime::WindowId, window_lifetime_host::WindowOwner};

#[derive(Clone, Copy, Eq, PartialEq)]
enum Phase {
    Off,
    Dispatching,
    Waiting,
    Issuing,
    Cancelled,
    Pending,
    Checking,
    Witnessed,
    Drained,
    Failed,
}

struct Receipt {
    source: Weak<WindowOwner>,
    reserved: Rc<WindowOwner>,
    browser: Browser,
    context: RequestContext,
}

thread_local! {
    static PHASE: Cell<Phase> = const { Cell::new(Phase::Off) };
    static WINDOWS: Cell<u8> = const { Cell::new(0) };
    static RECEIPT: RefCell<Option<Receipt>> = const { RefCell::new(None) };
}

pub(crate) enum Exit {
    Helper(i32),
    Verified,
    Failed,
}

pub(crate) fn run(start: impl FnOnce() -> Result<i32, Box<dyn std::error::Error>>) -> Exit {
    if PHASE.with(|state| state.get() != Phase::Off) {
        return Exit::Failed;
    }
    PHASE.with(|state| state.set(Phase::Dispatching));
    WINDOWS.with(|count| count.set(0));
    let result = start();
    let phase = PHASE.with(|state| state.replace(Phase::Off));
    let count = WINDOWS.with(Cell::get);
    match result {
        Ok(0) if phase == Phase::Drained && count == 1 => Exit::Verified,
        Ok(code) if phase == Phase::Dispatching && count == 0 => Exit::Helper(code),
        _ => Exit::Failed,
    }
}

pub(super) fn prepare_primary() -> std::io::Result<Option<String>> {
    if PHASE.with(Cell::get) != Phase::Dispatching {
        return Ok(None);
    }
    let port = std::env::var("SYMUL_CONTEXT_CANCEL_FIXTURE_PORT")
        .ok()
        .and_then(|value| {
            let port = value.parse::<u16>().ok()?;
            (port != 0 && value == port.to_string()).then_some(port)
        })
        .ok_or_else(|| std::io::Error::other("missing synthetic context fixture port"))?;
    PHASE.with(|state| state.set(Phase::Waiting));
    Ok(Some(format!(
        "http://127.0.0.1:{port}/context-cancel-source"
    )))
}

fn reject(reason: &'static str) {
    let previous = PHASE.with(|state| state.replace(Phase::Failed));
    let receipt = RECEIPT.with(|slot| slot.borrow_mut().take());
    if let Some(receipt) = receipt {
        if receipt.reserved.fixture_context_is_reserved() {
            receipt.reserved.create_aborted();
        }
        drop(receipt);
    }
    if previous != Phase::Failed {
        eprintln!("Symul context cancel fixture rejected: {reason}");
    }
}

pub(super) fn window_created() {
    if PHASE.with(Cell::get) != Phase::Off
        && WINDOWS.with(|count| {
            let before = count.get();
            count.set(before.saturating_add(1));
            before != 0
        })
    {
        reject("unexpected extra native HostWindow creation");
    }
}

pub(super) fn window_destroyed() {
    match PHASE.with(Cell::get) {
        Phase::Off | Phase::Failed => {}
        Phase::Witnessed => PHASE.with(|state| state.set(Phase::Drained)),
        // Drop the optional retained RequestContext on the UI thread *before*
        // the ordinary lifetime observer can quit the message loop.
        _ => reject("normal window closed before the asynchronous receipt"),
    }
}

pub(super) fn accelerator(
    owner: &Rc<WindowOwner>,
    tabs: &Tabs,
    window: &Window,
    command: i32,
) -> bool {
    if command != app_menu::OPEN_MENU || PHASE.with(Cell::get) == Phase::Off {
        return false;
    }
    // Only the dedicated fixture consumes Alt+F. No outside window can arm it.
    if PHASE.with(Cell::get) != Phase::Waiting {
        return true;
    }
    let Some(browser) = tabs.owned_page_audio_browser(window) else {
        reject("normal source has no live active mounted browser");
        return true;
    };
    if WINDOWS.with(Cell::get) != 1 {
        reject("normal source ownership was not exact");
        return true;
    }
    issue(owner, window, browser, true);
    true
}

fn issue(owner: &Rc<WindowOwner>, window: &Window, browser: Browser, cancel: bool) {
    let Some(reserved) = owner.fixture_context_reservation(window, &browser) else {
        reject("normal source could not reserve the pending window");
        return;
    };
    if !owner.fixture_context_route(&reserved, &browser) {
        reserved.create_aborted();
        reject("the pending route was not eligible before issuing");
        return;
    }

    PHASE.with(|state| state.set(Phase::Issuing));
    let mut handler = ContextReady::new(reserved.fixture_id());
    let context = request_context_create_context(
        Some(&RequestContextSettings::default()),
        Some(&mut handler),
    );
    // No call to window_create_top_level was attempted for either reservation.
    // For the first request, cancel on this stack, before the next UI task.
    if cancel {
        reserved.create_aborted();
    }
    let Some(context) = context.filter(|_| PHASE.with(Cell::get) == Phase::Issuing) else {
        if !cancel {
            reserved.create_aborted();
        }
        reject("context factory failed or callback was not deferred");
        return;
    };
    RECEIPT.with(|slot| {
        slot.replace(Some(Receipt {
            source: Rc::downgrade(owner),
            reserved,
            browser,
            context,
        }));
    });
    let next = if cancel {
        Phase::Cancelled
    } else {
        Phase::Pending
    };
    PHASE.with(|state| state.set(next));
    if cancel {
        println!("Symul context cancel fixture: reservation cancelled");
    }
}

fn isolated(a: &RequestContext, other: &RequestContext) -> bool {
    a.is_global() == 0
        && CefString::from(&a.cache_path()).to_string().is_empty()
        && a.is_same(Some(&mut other.clone())) == 0
        && other.is_same(Some(&mut a.clone())) == 0
        && a.is_sharing_with(Some(&mut other.clone())) == 0
        && other.is_sharing_with(Some(&mut a.clone())) == 0
}

fn receive(id: WindowId, context: Option<&mut RequestContext>) {
    if currently_on(ThreadId::UI) == 0 {
        // CEF documents this as a browser UI-thread callback. No other thread
        // may access the witness; the originating fixture will not verify.
        eprintln!("Symul context cancel fixture rejected: callback was not on the UI thread");
        return;
    }
    let phase = PHASE.with(Cell::get);
    if !matches!(phase, Phase::Cancelled | Phase::Pending) {
        reject("init callback predated issue completion or repeated");
        return;
    }
    PHASE.with(|state| state.set(Phase::Checking));
    let Some(mut receipt) = RECEIPT.with(|slot| slot.borrow_mut().take()) else {
        reject("init callback had no exact pending receipt");
        return;
    };
    let matched = id == receipt.reserved.fixture_id()
        && context.is_some_and(|context| {
            context.is_same(Some(&mut receipt.context)) != 0
                && receipt.context.is_same(Some(context)) != 0
                && request_context_get_global_context()
                    .is_some_and(|global| isolated(context, &global))
        });

    // One predicate for both callbacks; test its decision against the real
    // normal-owner/slot ledger, not the fixture's expectation alone.
    let source = receipt.source.upgrade();
    let admitted = source
        .as_ref()
        .is_some_and(|owner| owner.fixture_context_route(&receipt.reserved, &receipt.browser));
    let was_pending = phase == Phase::Pending;
    if was_pending && receipt.reserved.fixture_context_is_reserved() {
        receipt.reserved.create_aborted();
    }
    let receipt_intact = source
        .as_ref()
        .and_then(|owner| owner.fixture_context_cancelled(id, &receipt.browser));
    let browser = receipt.browser.clone();
    drop(receipt);
    let Some((source, window)) = source.zip(receipt_intact) else {
        reject("late callback did not leave the exact normal source intact");
        return;
    };
    if !matched
        || admitted != was_pending
        || WINDOWS.with(Cell::get) != 1
        || PHASE.with(Cell::get) != Phase::Checking
    {
        reject("late callback disagreed with exact context or live reservation");
        return;
    }
    if was_pending {
        PHASE.with(|state| state.set(Phase::Witnessed));
        println!("Symul context cancel fixture: fresh route admitted without native install");
    } else {
        println!("Symul context cancel fixture: exact late callback refused");
        issue(&source, &window, browser, false);
    }
}

wrap_request_context_handler! {
    struct ContextReady {
        id: WindowId,
    }
    impl RequestContextHandler {
        fn on_request_context_initialized(&self, context: Option<&mut RequestContext>) {
            receive(self.id, context);
        }
    }
}

#[test]
fn a_helper_return_is_not_a_native_witness() {
    assert!(matches!(run(|| Ok(7)), Exit::Helper(7)));
}
