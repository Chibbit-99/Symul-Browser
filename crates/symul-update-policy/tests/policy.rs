use symul_update_policy::{
    Architecture, ArtifactKind, ArtifactMeasurement, Channel, Checkpoint, CheckpointStore,
    CheckpointWriteError, Decision, MANIFEST_BYTES, MAX_ARTIFACT_BYTES, MAX_LIFETIME_SECONDS,
    MAX_SIGNATURE_BYTES, ManifestAuthenticator, Offer, Platform, Policy, Reject, Target, Version,
};

const TARGET: Target = Target {
    platform: Platform::Linux,
    architecture: Architecture::X86_64,
    channel: Channel::Stable,
    artifact: ArtifactKind::Deb,
};
const INSTALLED: Version = Version(1, 1, 9);
const LATER: Version = Version(1, 2, 0);
const FUTURE_VERSION: Version = Version(2, 0, 0);
const NOW: u64 = 1_000;
const EXPIRES: u64 = 1_100;
const SIGNATURE: &[u8] = b"synthetic test proof only";
const ARTIFACT: ArtifactMeasurement = ArtifactMeasurement {
    bytes: 123,
    sha256: [0x5a; 32],
};

fn put_word(b: &mut [u8; MANIFEST_BYTES], at: usize, n: u64) {
    b[at..at + 8].copy_from_slice(&n.to_be_bytes());
}

fn manifest(seq: u64, version: Version) -> [u8; MANIFEST_BYTES] {
    let mut b = [0; MANIFEST_BYTES];
    b[..8].copy_from_slice(b"SYMUPD1\0");
    b[8..12].copy_from_slice(&[1, 1, 1, 1]);
    b[12..14].copy_from_slice(&version.0.to_be_bytes());
    b[14..16].copy_from_slice(&version.1.to_be_bytes());
    b[16..18].copy_from_slice(&version.2.to_be_bytes());
    put_word(&mut b, 18, seq);
    put_word(&mut b, 26, NOW);
    put_word(&mut b, 34, EXPIRES);
    put_word(&mut b, 42, ARTIFACT.bytes);
    b[50..].copy_from_slice(&ARTIFACT.sha256);
    b
}

struct FixtureOnly(Vec<[u8; MANIFEST_BYTES]>);

impl ManifestAuthenticator for FixtureOnly {
    fn authenticate(&self, exact_manifest: &[u8], signature: &[u8]) -> bool {
        signature == SIGNATURE && self.0.iter().any(|b| b.as_slice() == exact_manifest)
    }
}

#[derive(Default)]
struct FixtureStore(Option<Checkpoint>);

impl CheckpointStore for FixtureStore {
    fn compare_and_store(
        &mut self,
        expected: Option<Checkpoint>,
        next: Checkpoint,
    ) -> Result<(), CheckpointWriteError> {
        if self.0 != expected {
            return Err(CheckpointWriteError::Conflict);
        }
        self.0 = Some(next);
        Ok(())
    }
}

fn policy(input: &[[u8; MANIFEST_BYTES]]) -> Policy<FixtureOnly, FixtureStore> {
    Policy::new(
        TARGET,
        INSTALLED,
        None,
        FixtureOnly(input.to_vec()),
        FixtureStore::default(),
    )
    .unwrap()
}

fn available(result: Result<Decision, Reject>) -> Offer {
    let Decision::Available(offer) = result.unwrap() else {
        panic!("expected an update offer");
    };
    offer
}

#[test]
fn denied_by_default_and_mutated_bytes_cannot_advance_state() {
    let original = manifest(10, LATER);
    let mut unconfigured =
        Policy::new(TARGET, INSTALLED, None, (), FixtureStore::default()).unwrap();
    assert_eq!(
        unconfigured.evaluate(&original, SIGNATURE, NOW),
        Err(Reject::Unauthenticated)
    );
    let mut policy = policy(&[original]);
    let mut changed = original;
    changed[81] ^= 1;
    assert_eq!(
        policy.evaluate(&changed, SIGNATURE, NOW),
        Err(Reject::Unauthenticated)
    );
    assert_eq!(
        policy.evaluate(&original, b"bad proof", NOW),
        Err(Reject::Unauthenticated)
    );
    assert_eq!(policy.checkpoint(), None);
    assert_eq!(
        available(policy.evaluate(&original, SIGNATURE, NOW)).version(),
        LATER
    );
}

#[test]
fn parser_and_signature_bounds_are_checked_before_the_boundary() {
    struct PanicIfUsed;
    impl ManifestAuthenticator for PanicIfUsed {
        fn authenticate(&self, _: &[u8], _: &[u8]) -> bool {
            panic!("oversized or missing input crossed the boundary");
        }
    }
    let mut policy = Policy::new(
        TARGET,
        INSTALLED,
        None,
        PanicIfUsed,
        FixtureStore::default(),
    )
    .unwrap();
    let m = manifest(10, LATER);
    let mut appended = m.to_vec();
    appended.push(0);
    for invalid in [&m[..MANIFEST_BYTES - 1], appended.as_slice()] {
        assert_eq!(
            policy.evaluate(invalid, SIGNATURE, NOW),
            Err(Reject::PayloadLength)
        );
    }
    for invalid in [&[][..], &[0; MAX_SIGNATURE_BYTES + 1][..]] {
        assert_eq!(
            policy.evaluate(&m, invalid, NOW),
            Err(Reject::SignatureLength)
        );
    }
}

#[test]
fn parser_rejects_unknown_or_incoherent_manifest_encodings() {
    for (index, value) in [(0, 0), (8, 3), (9, 3), (10, 3), (11, 9), (8, 2)] {
        let mut m = manifest(10, LATER);
        m[index] = value;
        assert_eq!(
            policy(&[m]).evaluate(&m, SIGNATURE, NOW),
            Err(Reject::Malformed)
        );
    }
    let m = manifest(0, LATER);
    assert_eq!(
        policy(&[m]).evaluate(&m, SIGNATURE, NOW),
        Err(Reject::Malformed)
    );
}

#[test]
fn verification_is_scoped_to_exact_product_target() {
    for (index, value) in [(9, 2), (10, 2), (11, 2)] {
        let mut m = manifest(10, LATER);
        m[index] = value;
        assert_eq!(
            policy(&[m]).evaluate(&m, SIGNATURE, NOW),
            Err(Reject::TargetMismatch)
        );
    }
    let mut windows = manifest(10, LATER);
    windows[8] = 2;
    windows[11] = 3;
    assert_eq!(
        policy(&[windows]).evaluate(&windows, SIGNATURE, NOW),
        Err(Reject::TargetMismatch)
    );
    let target = Target {
        platform: Platform::Windows,
        artifact: ArtifactKind::WindowsExe,
        ..TARGET
    };
    let mut valid = Policy::new(
        target,
        INSTALLED,
        None,
        FixtureOnly(vec![windows]),
        FixtureStore::default(),
    )
    .unwrap();
    assert!(valid.evaluate(&windows, SIGNATURE, NOW).is_ok());
}

#[test]
fn expiration_issuance_and_lifetime_are_bounded_and_overflow_safe() {
    let m = manifest(10, LATER);
    let mut p = policy(&[m]);
    assert_eq!(p.evaluate(&m, SIGNATURE, 0), Err(Reject::UntrustedClock));
    assert_eq!(p.evaluate(&m, SIGNATURE, NOW - 1), Err(Reject::NotYetValid));
    assert_eq!(
        available(p.evaluate(&m, SIGNATURE, EXPIRES - 1)).expires_at(),
        EXPIRES
    );
    assert_eq!(p.evaluate(&m, SIGNATURE, EXPIRES), Err(Reject::Expired));
    for expires in [0, NOW, NOW + MAX_LIFETIME_SECONDS + 1, u64::MAX] {
        let mut m = m;
        put_word(&mut m, 34, expires);
        assert_eq!(
            policy(&[m]).evaluate(&m, SIGNATURE, NOW),
            Err(Reject::InvalidLifetime)
        );
    }
    let mut exact_bound = m;
    put_word(&mut exact_bound, 34, NOW + MAX_LIFETIME_SECONDS);
    let mut p = policy(&[exact_bound]);
    assert!(p.evaluate(&exact_bound, SIGNATURE, NOW).is_ok());
}

#[test]
fn checkpoint_denies_replay_and_rollback_after_restart() {
    let accepted = manifest(10, FUTURE_VERSION);
    let low_seq = manifest(9, FUTURE_VERSION);
    let same_seq = manifest(10, Version(3, 0, 0));
    let low_version = manifest(11, LATER);
    let refresh = manifest(12, FUTURE_VERSION);
    let mut first = policy(&[accepted]);
    let offer = available(first.evaluate(&accepted, SIGNATURE, NOW + 1));
    let c = first.checkpoint().unwrap();
    let mut reopened = Policy::new(
        TARGET,
        INSTALLED,
        Some(c),
        FixtureOnly(vec![accepted, low_seq, same_seq, low_version, refresh]),
        FixtureStore(Some(c)),
    )
    .unwrap();
    assert_eq!(
        reopened.match_artifact_measurement(&offer, ARTIFACT, NOW + 1),
        Err(Reject::StaleOffer)
    );
    for (m, expected) in [
        (accepted, Reject::Replay),
        (same_seq, Reject::Replay),
        (low_seq, Reject::SequenceRollback),
        (low_version, Reject::VersionRollback),
    ] {
        assert_eq!(reopened.evaluate(&m, SIGNATURE, NOW + 1), Err(expected));
        assert_eq!(reopened.checkpoint(), Some(c));
    }
    assert_eq!(
        reopened.evaluate(&refresh, SIGNATURE, NOW),
        Err(Reject::ClockRollback)
    );
    assert!(reopened.evaluate(&refresh, SIGNATURE, NOW + 2).is_ok());
}

#[test]
fn checkpoint_must_be_valid_and_for_the_same_exact_target() {
    let valid = Checkpoint {
        target: TARGET,
        sequence: 7,
        version: LATER,
        artifact: ARTIFACT,
        checked_at: NOW,
    };
    for bad in [
        Checkpoint {
            sequence: 0,
            ..valid
        },
        Checkpoint {
            checked_at: 0,
            ..valid
        },
        Checkpoint {
            artifact: ArtifactMeasurement {
                bytes: 0,
                ..ARTIFACT
            },
            ..valid
        },
        Checkpoint {
            artifact: ArtifactMeasurement {
                bytes: MAX_ARTIFACT_BYTES + 1,
                ..ARTIFACT
            },
            ..valid
        },
        Checkpoint {
            artifact: ArtifactMeasurement {
                sha256: [0; 32],
                ..ARTIFACT
            },
            ..valid
        },
        Checkpoint {
            target: Target {
                channel: Channel::Preview,
                ..TARGET
            },
            ..valid
        },
    ] {
        assert!(matches!(
            Policy::new(TARGET, INSTALLED, Some(bad), (), FixtureStore::default()),
            Err(Reject::InvalidCheckpoint)
        ));
    }
}

#[test]
fn installed_semantic_version_cannot_be_reoffered_or_downgraded() {
    for version in [INSTALLED, Version(0, u16::MAX, u16::MAX), Version(1, 1, 8)] {
        let m = manifest(90, version);
        let replay = manifest(89, LATER);
        let mut p = policy(&[m, replay]);
        assert_eq!(p.evaluate(&m, SIGNATURE, NOW), Ok(Decision::NoUpdate));
        assert_eq!(p.checkpoint().unwrap().sequence, 90);
        assert_eq!(
            p.evaluate(&replay, SIGNATURE, NOW),
            Err(Reject::SequenceRollback)
        );
    }
}

#[test]
fn rejects_invalid_artifact_digest_or_size_but_accepts_exact_maximum() {
    for size in [0, MAX_ARTIFACT_BYTES + 1] {
        let mut m = manifest(10, LATER);
        put_word(&mut m, 42, size);
        assert_eq!(
            policy(&[m]).evaluate(&m, SIGNATURE, NOW),
            Err(Reject::InvalidArtifact)
        );
    }
    let mut zero_digest = manifest(10, LATER);
    zero_digest[50..].fill(0);
    assert_eq!(
        policy(&[zero_digest]).evaluate(&zero_digest, SIGNATURE, NOW),
        Err(Reject::InvalidArtifact)
    );
    let mut max = manifest(10, LATER);
    put_word(&mut max, 42, MAX_ARTIFACT_BYTES);
    assert!(policy(&[max]).evaluate(&max, SIGNATURE, NOW).is_ok());
}

#[test]
fn artifact_requires_both_measurements_and_current_unexpired_offer() {
    let first = manifest(10, LATER);
    let second = manifest(11, FUTURE_VERSION);
    let mut policy = policy(&[first, second]);
    let offer = available(policy.evaluate(&first, SIGNATURE, NOW + 1));
    assert_eq!(
        policy.match_artifact_measurement(&offer, ARTIFACT, NOW + 1),
        Ok(())
    );
    for bad in [
        ArtifactMeasurement {
            bytes: ARTIFACT.bytes + 1,
            ..ARTIFACT
        },
        ArtifactMeasurement {
            sha256: [0x5b; 32],
            ..ARTIFACT
        },
    ] {
        assert_eq!(
            policy.match_artifact_measurement(&offer, bad, NOW + 1),
            Err(Reject::ArtifactMismatch)
        );
    }
    policy.evaluate(&second, SIGNATURE, NOW + 2).unwrap();
    assert_eq!(
        policy.match_artifact_measurement(&offer, ARTIFACT, NOW + 2),
        Err(Reject::StaleOffer)
    );
}

#[test]
fn seeing_expiry_then_a_backwards_clock_does_not_revive_the_offer() {
    let first = manifest(10, LATER);
    let second = manifest(11, FUTURE_VERSION);
    let mut p = policy(&[first, second]);
    let offer = available(p.evaluate(&first, SIGNATURE, NOW));
    assert_eq!(
        p.match_artifact_measurement(&offer, ARTIFACT, EXPIRES),
        Err(Reject::Expired)
    );
    assert_eq!(
        p.match_artifact_measurement(&offer, ARTIFACT, EXPIRES - 1),
        Err(Reject::ClockRollback)
    );
    assert_eq!(
        p.evaluate(&second, SIGNATURE, EXPIRES - 1),
        Err(Reject::ClockRollback)
    );
    assert_eq!(
        p.match_artifact_measurement(&offer, ARTIFACT, EXPIRES),
        Err(Reject::StaleOffer)
    );
}

#[test]
fn failed_or_uncertain_storage_never_exposes_a_new_decision() {
    struct FailAt(u64, CheckpointWriteError);
    impl CheckpointStore for FailAt {
        fn compare_and_store(
            &mut self,
            _: Option<Checkpoint>,
            next: Checkpoint,
        ) -> Result<(), CheckpointWriteError> {
            if next.sequence == self.0 {
                return Err(self.1);
            }
            Ok(())
        }
    }

    let first = manifest(10, LATER);
    let second = manifest(11, FUTURE_VERSION);
    for error in [
        CheckpointWriteError::Conflict,
        CheckpointWriteError::Unavailable,
    ] {
        let mut p = Policy::new(
            TARGET,
            INSTALLED,
            None,
            FixtureOnly(vec![first, second]),
            FailAt(11, error),
        )
        .unwrap();
        let prior = available(p.evaluate(&first, SIGNATURE, NOW));
        let prior_checkpoint = p.checkpoint();
        assert_eq!(
            p.evaluate(&second, SIGNATURE, NOW + 1),
            Err(Reject::CheckpointWrite(error))
        );
        assert_eq!(p.checkpoint(), prior_checkpoint);
        assert_eq!(
            p.match_artifact_measurement(&prior, ARTIFACT, NOW + 1),
            Err(Reject::ReloadRequired)
        );
        assert_eq!(
            p.evaluate(&second, SIGNATURE, NOW + 2),
            Err(Reject::ReloadRequired)
        );
    }
}

#[test]
fn concurrent_winner_cannot_be_overwritten_and_must_be_reloaded() {
    use std::{cell::Cell, rc::Rc};

    #[derive(Clone, Default)]
    struct Shared(Rc<Cell<Option<Checkpoint>>>);
    impl CheckpointStore for Shared {
        fn compare_and_store(
            &mut self,
            expected: Option<Checkpoint>,
            next: Checkpoint,
        ) -> Result<(), CheckpointWriteError> {
            if self.0.get() != expected {
                return Err(CheckpointWriteError::Conflict);
            }
            self.0.set(Some(next));
            Ok(())
        }
    }

    let first = manifest(10, LATER);
    let second = manifest(11, FUTURE_VERSION);
    let store = Shared::default();
    let mut left = Policy::new(
        TARGET,
        INSTALLED,
        None,
        FixtureOnly(vec![first]),
        store.clone(),
    )
    .unwrap();
    let mut right = Policy::new(
        TARGET,
        INSTALLED,
        None,
        FixtureOnly(vec![second]),
        store.clone(),
    )
    .unwrap();
    let winner = available(right.evaluate(&second, SIGNATURE, NOW));
    assert_eq!(winner.version(), FUTURE_VERSION);
    assert_eq!(
        left.evaluate(&first, SIGNATURE, NOW),
        Err(Reject::CheckpointWrite(CheckpointWriteError::Conflict))
    );
    assert_eq!(left.checkpoint(), None);
    assert_eq!(store.0.get(), right.checkpoint());
}

#[test]
fn restart_before_download_requires_fresh_metadata_without_losing_high_water() {
    use std::{cell::Cell, rc::Rc};

    // Deliberately outlives each Policy, but is not a real disk store.
    #[derive(Clone, Default)]
    struct SharedCheckpoint(Rc<Cell<Option<Checkpoint>>>);
    impl CheckpointStore for SharedCheckpoint {
        fn compare_and_store(
            &mut self,
            expected: Option<Checkpoint>,
            next: Checkpoint,
        ) -> Result<(), CheckpointWriteError> {
            if self.0.get() != expected {
                return Err(CheckpointWriteError::Conflict);
            }
            self.0.set(Some(next));
            Ok(())
        }
    }

    let app_1_0 = Version(1, 0, 0);
    let app_1_1 = Version(1, 1, 0);
    let ten = manifest(10, app_1_1);
    let older = manifest(9, app_1_1);
    let mut expired = manifest(11, app_1_1);
    put_word(&mut expired, 34, NOW + 1);
    let mut fresh = manifest(12, app_1_1);
    put_word(&mut fresh, 26, NOW + 2);
    put_word(&mut fresh, 34, EXPIRES + 2);
    let current = manifest(13, app_1_1);
    let downgrade = manifest(14, Version(1, 0, 1));
    let store = SharedCheckpoint::default();
    let reopen = |installed| {
        Policy::new(
            TARGET,
            installed,
            store.0.get(),
            FixtureOnly(vec![ten, older, expired, fresh, current, downgrade]),
            store.clone(),
        )
        .unwrap()
    };

    let mut first = reopen(app_1_0);
    let offer = available(first.evaluate(&ten, SIGNATURE, NOW));
    assert_eq!(offer.version(), app_1_1);
    let accepted = store.0.get().unwrap();
    assert_eq!((accepted.sequence, accepted.version), (10, app_1_1));
    drop(first);

    let mut restarted = reopen(app_1_0);
    assert_eq!(
        restarted.match_artifact_measurement(&offer, ARTIFACT, NOW),
        Err(Reject::StaleOffer)
    );
    assert_eq!(
        restarted.evaluate(&ten, SIGNATURE, NOW),
        Err(Reject::Replay)
    );
    assert_eq!(
        restarted.evaluate(&older, SIGNATURE, NOW),
        Err(Reject::SequenceRollback)
    );
    assert_eq!(
        restarted.evaluate(&expired, SIGNATURE, NOW + 1),
        Err(Reject::Expired)
    );
    assert_eq!(store.0.get(), Some(accepted));
    let retry = available(restarted.evaluate(&fresh, SIGNATURE, NOW + 2));
    assert_eq!(retry.version(), app_1_1);
    assert_eq!(retry.expires_at(), EXPIRES + 2);
    assert_eq!(store.0.get().unwrap().sequence, 12);
    drop(restarted);

    // Simulate the observed installed version only; nothing is installed here.
    let mut upgraded = reopen(app_1_1);
    assert_eq!(
        upgraded.evaluate(&current, SIGNATURE, NOW + 3),
        Ok(Decision::NoUpdate)
    );
    let high_water = store.0.get().unwrap();
    assert_eq!((high_water.sequence, high_water.version), (13, app_1_1));
    drop(upgraded);

    let mut rolled_back_app = reopen(app_1_0);
    assert_eq!(rolled_back_app.checkpoint(), Some(high_water));
    assert_eq!(
        rolled_back_app.evaluate(&current, SIGNATURE, NOW + 4),
        Err(Reject::Replay)
    );
    assert_eq!(
        rolled_back_app.evaluate(&downgrade, SIGNATURE, NOW + 4),
        Err(Reject::VersionRollback)
    );
    assert_eq!(store.0.get(), Some(high_water));
}

#[test]
fn same_bytes_and_release_metadata_do_not_make_offers_interchangeable_across_targets() {
    let primary_manifest = manifest(10, LATER);
    let scopes = [
        (
            Target {
                channel: Channel::Preview,
                ..TARGET
            },
            10,
        ),
        (
            Target {
                artifact: ArtifactKind::AppImage,
                ..TARGET
            },
            11,
        ),
    ];

    for (secondary_target, target_offset) in scopes {
        // Change only the signed channel or artifact-kind marker. Both records describe
        // the same version, sequence, validity interval, length and digest.
        let mut secondary_manifest = primary_manifest;
        secondary_manifest[target_offset] = 2;
        let mut primary = policy(&[primary_manifest]);
        let mut secondary = Policy::new(
            secondary_target,
            INSTALLED,
            None,
            FixtureOnly(vec![secondary_manifest]),
            FixtureStore::default(),
        )
        .unwrap();
        let primary_offer = available(primary.evaluate(&primary_manifest, SIGNATURE, NOW));
        let secondary_offer = available(secondary.evaluate(&secondary_manifest, SIGNATURE, NOW));
        let primary_checkpoint = primary.checkpoint().unwrap();
        let secondary_checkpoint = secondary.checkpoint().unwrap();
        assert_eq!(primary_checkpoint.target, TARGET);
        assert_eq!(secondary_checkpoint.target, secondary_target);
        assert_eq!(primary_checkpoint.sequence, secondary_checkpoint.sequence);
        assert_eq!(primary_offer.version(), secondary_offer.version());
        assert_eq!(primary_offer.expires_at(), secondary_offer.expires_at());

        assert_eq!(
            primary.match_artifact_measurement(&secondary_offer, ARTIFACT, NOW),
            Err(Reject::StaleOffer)
        );
        assert_eq!(
            secondary.match_artifact_measurement(&primary_offer, ARTIFACT, NOW),
            Err(Reject::StaleOffer)
        );
        assert_eq!(
            primary.match_artifact_measurement(&primary_offer, ARTIFACT, NOW),
            Ok(())
        );
        assert_eq!(
            secondary.match_artifact_measurement(&secondary_offer, ARTIFACT, NOW),
            Ok(())
        );
        assert_eq!(primary.checkpoint(), Some(primary_checkpoint));
        assert_eq!(secondary.checkpoint(), Some(secondary_checkpoint));
    }
}

#[test]
fn a_same_version_refresh_cannot_rebind_artifact_identity_even_after_restart() {
    use std::{cell::Cell, rc::Rc};

    #[derive(Clone, Default)]
    struct RecordingStore(Rc<Cell<(Option<Checkpoint>, usize)>>);
    impl CheckpointStore for RecordingStore {
        fn compare_and_store(
            &mut self,
            expected: Option<Checkpoint>,
            next: Checkpoint,
        ) -> Result<(), CheckpointWriteError> {
            let (prior, calls) = self.0.get();
            self.0.set((prior, calls + 1));
            if prior != expected {
                return Err(CheckpointWriteError::Conflict);
            }
            self.0.set((Some(next), calls + 1));
            Ok(())
        }
    }

    let initial = manifest(10, LATER);
    let mut digest_changed = manifest(11, LATER);
    digest_changed[50] ^= 1;
    let mut size_changed = manifest(12, LATER);
    put_word(&mut size_changed, 42, ARTIFACT.bytes + 1);
    let mut refreshed = manifest(13, LATER);
    put_word(&mut refreshed, 26, NOW + 5);
    put_word(&mut refreshed, 34, EXPIRES + 5);
    let replacement = ArtifactMeasurement {
        bytes: ARTIFACT.bytes + 2,
        sha256: [0x6b; 32],
    };
    let mut newer = manifest(14, FUTURE_VERSION);
    put_word(&mut newer, 42, replacement.bytes);
    newer[50..].copy_from_slice(&replacement.sha256);
    let older_app = manifest(15, LATER);
    let store = RecordingStore::default();
    let reopen = || {
        Policy::new(
            TARGET,
            INSTALLED,
            store.0.get().0,
            FixtureOnly(vec![
                initial,
                digest_changed,
                size_changed,
                refreshed,
                newer,
                older_app,
            ]),
            store.clone(),
        )
        .unwrap()
    };

    let mut first = reopen();
    let original_offer = available(first.evaluate(&initial, SIGNATURE, NOW));
    let initial_checkpoint = first.checkpoint().unwrap();
    assert_eq!(initial_checkpoint.artifact, ARTIFACT);
    assert_eq!(store.0.get(), (Some(initial_checkpoint), 1));
    for (changed, now) in [(digest_changed, NOW + 1), (size_changed, NOW + 2)] {
        assert_eq!(
            first.evaluate(&changed, SIGNATURE, now),
            Err(Reject::ArtifactIdentityConflict)
        );
        assert_eq!(first.checkpoint(), Some(initial_checkpoint));
        assert_eq!(store.0.get(), (Some(initial_checkpoint), 1));
    }
    assert_eq!(
        first.match_artifact_measurement(&original_offer, ARTIFACT, NOW + 2),
        Ok(())
    );
    assert_eq!(
        first.evaluate(&initial, SIGNATURE, NOW + 1),
        Err(Reject::ClockRollback)
    );
    assert_eq!(store.0.get(), (Some(initial_checkpoint), 1));
    drop(first);

    let mut restarted = reopen();
    assert_eq!(
        restarted.match_artifact_measurement(&original_offer, ARTIFACT, NOW + 3),
        Err(Reject::StaleOffer)
    );
    for (changed, now) in [(digest_changed, NOW + 3), (size_changed, NOW + 4)] {
        assert_eq!(
            restarted.evaluate(&changed, SIGNATURE, now),
            Err(Reject::ArtifactIdentityConflict)
        );
        assert_eq!(restarted.checkpoint(), Some(initial_checkpoint));
        assert_eq!(store.0.get(), (Some(initial_checkpoint), 1));
    }
    let retry = available(restarted.evaluate(&refreshed, SIGNATURE, NOW + 5));
    let refresh_checkpoint = restarted.checkpoint().unwrap();
    assert_eq!(retry.version(), LATER);
    assert_eq!(retry.expires_at(), EXPIRES + 5);
    assert_eq!(refresh_checkpoint.sequence, 13);
    assert_eq!(refresh_checkpoint.artifact, ARTIFACT);
    assert_eq!(store.0.get(), (Some(refresh_checkpoint), 2));
    assert_eq!(
        restarted.match_artifact_measurement(&retry, ARTIFACT, NOW + 5),
        Ok(())
    );
    drop(restarted);

    let mut next = reopen();
    let accepted_newer = available(next.evaluate(&newer, SIGNATURE, NOW + 6));
    let new_checkpoint = next.checkpoint().unwrap();
    assert_eq!(accepted_newer.version(), FUTURE_VERSION);
    assert_eq!(new_checkpoint.artifact, replacement);
    assert_eq!(store.0.get(), (Some(new_checkpoint), 3));
    assert_eq!(
        next.match_artifact_measurement(&accepted_newer, ARTIFACT, NOW + 6),
        Err(Reject::ArtifactMismatch)
    );
    assert_eq!(
        next.match_artifact_measurement(&accepted_newer, replacement, NOW + 6),
        Ok(())
    );
    drop(next);

    let mut final_session = reopen();
    assert_eq!(
        final_session.evaluate(&older_app, SIGNATURE, NOW + 7),
        Err(Reject::VersionRollback)
    );
    assert_eq!(
        final_session.evaluate(&newer, SIGNATURE, NOW + 7),
        Err(Reject::Replay)
    );
    assert_eq!(final_session.checkpoint(), Some(new_checkpoint));
    assert_eq!(store.0.get(), (Some(new_checkpoint), 3));
}
