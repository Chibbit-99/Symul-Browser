//! Common native-session control flow. The platform host must verify its
//! bootstrap, runtime, call thread and owned-window receipts separately.

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DispatchPolicy {
    /// Linux's existing CEF-managed process dispatch.
    CefDisambiguates,
    /// Positive browser-role evidence from the platform host.
    BrowserOnly,
    /// Positive supported helper-role evidence from the platform host.
    HelperOnly,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Dispatch {
    Browser,
    HelperExited(i32),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DispatchRefused;

/// Interpret a single completed native dispatch; do not allocate browser
/// state or initialize CEF until the result is explicitly `Browser`.
pub fn route_dispatch(policy: DispatchPolicy, result: i32) -> Result<Dispatch, DispatchRefused> {
    match (policy, result) {
        (DispatchPolicy::CefDisambiguates | DispatchPolicy::BrowserOnly, -1) => {
            Ok(Dispatch::Browser)
        }
        (DispatchPolicy::CefDisambiguates | DispatchPolicy::HelperOnly, code) if code >= 0 => {
            Ok(Dispatch::HelperExited(code))
        }
        _ => Err(DispatchRefused),
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SessionError {
    InitializeRefused,
    LoopEndedBeforeDrain,
}

/// Call the message loop once only after successful initialization, and only
/// permit native shutdown after the host reports its owned session drained.
/// All callbacks run synchronously on the calling thread. A role, thread or
/// drain boolean is not a substitute for platform ownership evidence.
pub fn run_initialized(
    initialize_result: i32,
    drained: impl Fn() -> bool,
    run_loop: impl FnOnce(),
    shutdown: impl FnOnce(),
) -> Result<(), SessionError> {
    if initialize_result != 1 {
        return Err(SessionError::InitializeRefused);
    }
    if !drained() {
        run_loop();
    }
    if !drained() {
        return Err(SessionError::LoopEndedBeforeDrain);
    }
    shutdown();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};

    #[test]
    fn desktop_does_not_infer_a_windows_role_from_the_cef_result() {
        for (policy, result, expected) in [
            (DispatchPolicy::BrowserOnly, -1, Ok(Dispatch::Browser)),
            (DispatchPolicy::HelperOnly, 0, Ok(Dispatch::HelperExited(0))),
            (
                DispatchPolicy::HelperOnly,
                73,
                Ok(Dispatch::HelperExited(73)),
            ),
            (DispatchPolicy::BrowserOnly, 0, Err(DispatchRefused)),
            (DispatchPolicy::HelperOnly, -1, Err(DispatchRefused)),
            (DispatchPolicy::HelperOnly, -2, Err(DispatchRefused)),
            (DispatchPolicy::CefDisambiguates, -1, Ok(Dispatch::Browser)),
            (
                DispatchPolicy::CefDisambiguates,
                42,
                Ok(Dispatch::HelperExited(42)),
            ),
            (DispatchPolicy::CefDisambiguates, -2, Err(DispatchRefused)),
        ] {
            assert_eq!(route_dispatch(policy, result), expected);
        }
    }

    #[test]
    fn refusal_never_enters_loop_or_shutdown_and_never_reads_drain() {
        for result in [0, -1, 2] {
            assert_eq!(
                run_initialized(
                    result,
                    || panic!("drain"),
                    || panic!("loop"),
                    || panic!("shutdown")
                ),
                Err(SessionError::InitializeRefused)
            );
        }
    }

    #[test]
    fn draining_before_the_loop_still_shuts_down_exactly_once() {
        let shutdowns = Cell::new(0);
        assert_eq!(
            run_initialized(
                1,
                || true,
                || panic!("already drained"),
                || shutdowns.set(shutdowns.get() + 1)
            ),
            Ok(())
        );
        assert_eq!(shutdowns.get(), 1);
    }

    #[test]
    fn an_early_loop_return_does_not_permit_shutdown() {
        let looped = Cell::new(false);
        assert_eq!(
            run_initialized(1, || false, || looped.set(true), || panic!("not drained")),
            Err(SessionError::LoopEndedBeforeDrain)
        );
        assert!(looped.get());
    }

    #[test]
    fn native_loop_then_drain_then_shutdown_stay_ordered() {
        let receipt = Cell::new(false);
        let trace = RefCell::new(Vec::new());
        let caller = std::thread::current().id();
        let state = run_initialized(
            1,
            || receipt.get(),
            || {
                assert_eq!(std::thread::current().id(), caller);
                trace.borrow_mut().push("loop");
                receipt.set(true);
            },
            || {
                assert_eq!(std::thread::current().id(), caller);
                assert!(receipt.get());
                trace.borrow_mut().push("shutdown");
            },
        );
        assert_eq!(state, Ok(()));
        assert_eq!(trace.into_inner(), ["loop", "shutdown"]);
    }
}
