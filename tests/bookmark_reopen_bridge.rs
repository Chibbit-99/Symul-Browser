#![cfg(all(target_os = "linux", feature = "desktop"))]

use std::{cell::Cell, num::NonZeroU64};

use symul_bookmark_store::{Record, Snapshot};

#[path = "../src/linux/bookmark_reopen_bridge.rs"]
mod bookmark_reopen_bridge;
#[path = "../src/linux/bookmark_reopen_intent.rs"]
mod bookmark_reopen_intent;
#[path = "../src/linux/link_shelf/eligible_site.rs"]
mod eligible_site;

use bookmark_reopen_bridge::{Flow, GrantedRoot};
use bookmark_reopen_intent::Source;

type Stamp = Source<u64, u64, u64>;
const ROOT: &str = "http://127.0.0.1:8123/";
const SOURCE: Stamp = Stamp {
    window: 1,
    tab: 2,
    browser: 3,
    ticket: 4,
    document: 5,
    generation: 6,
};

fn link(raw: &str) -> Record {
    Record::Link {
        id: 1,
        parent: None,
        order: 0,
        title: "Poisoned label: https://not-the-target.invalid/".into(),
        url: raw.into(),
    }
}

fn from_records(records: Vec<Record>) -> Option<Flow<u64, u64, u64>> {
    let snapshot = Snapshot::new(records).unwrap();
    Some(Flow::new(
        SOURCE.window,
        NonZeroU64::new(7).unwrap(),
        GrantedRoot::from_snapshot(&snapshot, eligible_site::parse)?,
    ))
}

#[test]
fn explicit_open_uses_the_exact_stored_root_not_the_label_or_a_reloaded_file() {
    let flow = from_records(vec![link(ROOT)]).unwrap();
    let navigation = Cell::new(0);
    let review = flow.review(SOURCE).unwrap();
    assert_eq!(
        (review.host.as_str(), review.secure, review.port),
        ("127.0.0.1", false, 8123)
    );
    assert_eq!(navigation.get(), 0);
    assert_eq!(
        flow.open(
            review.id,
            || Some(SOURCE),
            |root| {
                navigation.set(navigation.get() + 1);
                root.to_string()
            }
        ),
        Some(ROOT.to_owned())
    );
    assert!(
        flow.open(review.id, || Some(SOURCE), |_| panic!())
            .is_none()
    );
    assert_eq!(navigation.get(), 1);
}

#[test]
fn only_validated_first_create_shape_and_exact_safe_site_roots_create_authority() {
    assert!(from_records(vec![]).is_none());
    let folder = Record::Folder {
        id: 3,
        parent: None,
        order: 1,
        title: "Folder".into(),
    };
    assert!(from_records(vec![link(ROOT), folder]).is_none());
    for target in [
        "https://user:secret@example.invalid/",
        "https://example.invalid",
        "https://example.invalid/path",
        "https://example.invalid/?query",
        "https://example.invalid/#fragment",
        "file:///tmp/fixture",
        "javascript:alert(1)",
    ] {
        assert!(from_records(vec![link(target)]).is_none());
    }
}

#[test]
fn source_and_second_capture_are_required_before_any_navigation() {
    let flow = from_records(vec![link(ROOT)]).unwrap();
    let other_window = Stamp {
        window: 20,
        ..SOURCE
    };
    assert!(flow.review(other_window).is_none());
    for invalid in [
        None,
        Some(Stamp {
            ticket: 21,
            ..SOURCE
        }),
        Some(Stamp { tab: 22, ..SOURCE }),
        Some(Stamp {
            document: 23,
            ..SOURCE
        }),
        Some(Stamp {
            generation: 24,
            ..SOURCE
        }),
    ] {
        let review = flow.review(SOURCE).unwrap();
        let mut receipts = [Some(SOURCE), invalid].into_iter();
        assert!(
            flow.open(review.id, || receipts.next().unwrap(), |_| panic!())
                .is_none()
        );
        assert!(
            flow.open(review.id, || Some(SOURCE), |_| panic!())
                .is_none()
        );
    }
}

#[test]
fn reentrant_dismissal_invalidates_an_authorized_open_and_grant_loss_is_permanent() {
    let flow = from_records(vec![link(ROOT)]).unwrap();
    let review = flow.review(SOURCE).unwrap();
    let captures = Cell::new(0);
    assert!(
        flow.open(
            review.id,
            || {
                captures.set(captures.get() + 1);
                if captures.get() == 2 {
                    flow.dismiss();
                }
                Some(SOURCE)
            },
            |_| panic!()
        )
        .is_none()
    );
    assert_eq!(captures.get(), 2);
    let fresh = flow.review(SOURCE).unwrap();
    assert!(
        flow.open(review.id, || Some(SOURCE), |_| panic!())
            .is_none()
    );
    flow.remove_grant();
    assert!(flow.open(fresh.id, || Some(SOURCE), |_| panic!()).is_none());
    assert!(flow.review(SOURCE).is_none());
}

#[test]
fn delayed_cancel_can_only_revoke_the_exact_review() {
    let flow = from_records(vec![link(ROOT)]).unwrap();
    let old = flow.review(SOURCE).unwrap();
    assert!(flow.cancel(old.id));
    let current = flow.review(SOURCE).unwrap();
    assert!(!flow.cancel(old.id));
    assert!(flow.open(current.id, || Some(SOURCE), |_| ()).is_some());
}

#[test]
fn exact_cancel_retires_a_consumed_review_during_the_second_capture() {
    let flow = from_records(vec![link(ROOT)]).unwrap();
    let review = flow.review(SOURCE).unwrap();
    let captures = Cell::new(0);
    let cancelled = Cell::new((false, false));
    let dispatched = Cell::new(0);
    let outcome = flow.open(
        review.id,
        || {
            captures.set(captures.get() + 1);
            if captures.get() == 2 {
                cancelled.set((flow.cancel(review.id), flow.cancel(review.id)));
            }
            Some(SOURCE)
        },
        |_| dispatched.set(dispatched.get() + 1),
    );
    assert_eq!(captures.get(), 2);
    assert_eq!(
        (cancelled.get(), outcome, dispatched.get()),
        ((true, false), None, 0),
    );
    assert!(
        flow.open(review.id, || Some(SOURCE), |_| panic!())
            .is_none()
    );
    let current = flow.review(SOURCE).unwrap();
    assert!(flow.open(current.id, || Some(SOURCE), |_| ()).is_some());
}

#[test]
fn stale_exact_cancel_cannot_revoke_a_newer_review_during_its_second_capture() {
    let flow = from_records(vec![link(ROOT)]).unwrap();
    let old = flow.review(SOURCE).unwrap();
    assert!(flow.cancel(old.id));
    let current = flow.review(SOURCE).unwrap();
    let captures = Cell::new(0);
    let opened = flow.open(
        current.id,
        || {
            captures.set(captures.get() + 1);
            if captures.get() == 2 {
                assert!(!flow.cancel(old.id));
            }
            Some(SOURCE)
        },
        |root| root.as_str().to_owned(),
    );
    assert_eq!(captures.get(), 2);
    assert_eq!(opened.as_deref(), Some(ROOT));
}
