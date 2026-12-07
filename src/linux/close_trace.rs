//! Bounded, test-process-only close receipts for the offline-save fixture.

use std::{cell::Cell, io::Write};

const LIMIT: u8 = 64;

thread_local! {
    // The existing single-threaded CEF loop runs these callbacks on its main
    // thread. Helpers return before activation; all other tests stay disabled.
    static NEXT: Cell<u8> = const { Cell::new(0) };
}

#[derive(Debug)]
pub(super) enum Phase {
    CanCloseEnter,
    CanClosePending,
    CanCloseReady,
    BeforeCloseEnter,
    BeforeCloseApply,
    BeforeCloseApplied,
    BeforeCloseComplete,
    DestroyBegin,
    DestroyTabsClean,
    DestroyComplete,
    DrainReady,
    MessageLoopReturned,
    ShutdownEnter,
    ShutdownReturned,
}

pub(super) fn enable() {
    NEXT.set(1);
}

pub(super) fn record(phase: Phase, counts: impl FnOnce() -> Option<(usize, usize)>) {
    let seq = NEXT.get();
    if !(1..=LIMIT).contains(&seq) {
        return;
    }
    NEXT.set(seq + 1);
    let pid = std::process::id();
    // Never log native identities, addresses, file paths, titles, or payloads.
    // A closed stderr must not make a close callback panic.
    let mut stderr = std::io::stderr().lock();
    if let Some((windows, browsers)) = counts() {
        let _ = writeln!(
            stderr,
            "SYMUL_CLOSE_TRACE pid={pid} seq={seq} phase={phase:?} windows={windows} browsers={browsers}"
        );
    } else {
        let _ = writeln!(
            stderr,
            "SYMUL_CLOSE_TRACE pid={pid} seq={seq} phase={phase:?} windows=- browsers=-"
        );
    }
}
