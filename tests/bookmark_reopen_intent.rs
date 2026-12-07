#![cfg(test)]

use std::num::NonZeroU64;

#[path = "../src/linux/bookmark_reopen_intent.rs"]
mod bookmark_reopen_intent;
#[path = "../src/linux/link_shelf/eligible_site.rs"]
mod eligible_site;

use bookmark_reopen_intent::{ExactRoot, Reopen, Source};

type Stamp = Source<u64, u64, u64>;
const ROOT: &str = "https://example.invalid:8443/";
const CURRENT: Stamp = Stamp {
    window: 1,
    tab: 2,
    browser: 3,
    ticket: 6,
    document: 4,
    generation: 5,
};

fn intent(scope: u64) -> Reopen<u64, u64, u64> {
    Reopen::from_granted_root(
        CURRENT.window,
        NonZeroU64::new(scope).unwrap(),
        ExactRoot::parse(ROOT, eligible_site::parse).unwrap(),
    )
}

#[test]
fn reviews_a_redacted_site_and_dispatches_the_exact_root_only_once() {
    let mut state = intent(1);
    let review = state.begin(CURRENT).unwrap();
    assert_eq!(
        (review.host.as_str(), review.secure, review.port),
        ("example.invalid", true, 8443)
    );
    assert!(state.begin(CURRENT).is_none());
    let target = state
        .confirm(review.id, Some(CURRENT))
        .unwrap()
        .dispatch(NonZeroU64::new(1), Some(CURRENT), |url| {
            url.as_str().to_owned()
        })
        .unwrap();
    assert_eq!(target, ROOT);
    assert!(state.confirm(review.id, Some(CURRENT)).is_none());
}

#[test]
fn a_stale_action_neither_dispatches_nor_consumes_a_new_scope_review() {
    let mut first_scope = intent(10);
    let first = first_scope.begin(CURRENT).unwrap();
    first_scope.revoke();
    let next = first_scope.begin(CURRENT).unwrap();
    assert!(!first_scope.revoke_exact(first.id));
    assert!(first_scope.confirm(first.id, Some(CURRENT)).is_none());
    assert!(first_scope.confirm(next.id, Some(CURRENT)).is_some());

    let mut next_scope = intent(11);
    let fresh = next_scope.begin(CURRENT).unwrap();
    assert!(next_scope.confirm(first.id, Some(CURRENT)).is_none());
    assert!(next_scope.confirm(fresh.id, Some(CURRENT)).is_some());
}

#[test]
fn changed_owner_identities_and_missing_live_capture_consume_the_old_review() {
    for stamp in [
        None,
        Some(Stamp {
            window: 19,
            ..CURRENT
        }),
        Some(Stamp { tab: 19, ..CURRENT }),
        Some(Stamp {
            browser: 19,
            ..CURRENT
        }),
        Some(Stamp {
            ticket: 19,
            ..CURRENT
        }),
        Some(Stamp {
            document: 19,
            ..CURRENT
        }),
        Some(Stamp {
            generation: 19,
            ..CURRENT
        }),
    ] {
        let mut state = intent(1);
        let review = state.begin(CURRENT).unwrap();
        assert!(state.confirm(review.id, stamp).is_none());
        assert!(state.confirm(review.id, Some(CURRENT)).is_none());
        assert!(state.begin(CURRENT).is_some());
    }
}

#[test]
fn foreign_or_unknown_stamps_and_out_of_scope_urls_do_not_arm() {
    let mut state = intent(1);
    for stamp in [
        Stamp {
            window: 19,
            ..CURRENT
        },
        Stamp {
            browser: 0,
            ..CURRENT
        },
        Stamp {
            document: 0,
            ..CURRENT
        },
        Stamp {
            generation: u64::MAX,
            ..CURRENT
        },
    ] {
        assert!(state.begin(stamp).is_none());
    }
    for raw in [
        "https://example.invalid",
        "https://user@example.invalid/",
        "https://example.invalid/a",
        "https://example.invalid/?token",
        "https://example.invalid/#piece",
        "file:///tmp/fixture",
        "javascript:alert(1)",
    ] {
        assert!(ExactRoot::parse(raw, eligible_site::parse).is_none());
    }
}

#[test]
fn authorized_open_rechecks_scope_and_live_ticket_after_the_intent_borrow_ends() {
    for (scope, current) in [
        (None, Some(CURRENT)),
        (NonZeroU64::new(2), Some(CURRENT)),
        (NonZeroU64::new(1), None),
        (
            NonZeroU64::new(1),
            Some(Stamp {
                ticket: 19,
                ..CURRENT
            }),
        ),
    ] {
        let mut state = intent(1);
        let review = state.begin(CURRENT).unwrap();
        let request = state.confirm(review.id, Some(CURRENT)).unwrap();
        assert!(
            request
                .dispatch(scope, current, |_| unreachable!())
                .is_none()
        );
    }
}
