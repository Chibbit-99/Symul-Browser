use std::time::Duration;

use symul_portable::crash_reload::{CrashReload, RendererExit};

#[test]
fn rejecting_closed_and_clean_exits_keeps_renderers_independent() {
    let mut first = CrashReload::default();
    let mut second = CrashReload::default();
    for now in [10, 14, 19] {
        assert_eq!(
            first.record_exit(now, RendererExit::Unexpected, false),
            Some(Duration::ZERO)
        );
    }
    assert_eq!(first.record_exit(21, RendererExit::Clean, false), None);
    assert_eq!(first.record_exit(22, RendererExit::Unexpected, true), None);
    assert_eq!(
        first.record_exit(25, RendererExit::Unexpected, false),
        Some(Duration::from_secs(4))
    );
    assert_eq!(
        second.record_exit(25, RendererExit::Unexpected, false),
        Some(Duration::ZERO)
    );
}

#[test]
fn sustained_bursts_saturate_then_expire_at_the_exact_window_boundary() {
    let mut renderer = CrashReload::default();
    for now in 0..128 {
        let delay = renderer.record_exit(now, RendererExit::Unexpected, false);
        if now >= 6 {
            assert_eq!(delay, Some(Duration::from_secs(30)));
        }
    }
    assert_eq!(
        renderer.record_exit(60_125, RendererExit::Unexpected, false),
        Some(Duration::ZERO)
    );
    assert_eq!(
        renderer.record_exit(60_126, RendererExit::Unexpected, false),
        Some(Duration::ZERO)
    );
}
