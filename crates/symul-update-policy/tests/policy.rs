use std::num::NonZeroU32;
use symul_update_policy::ReleaseVersion::Stable;
use symul_update_policy::{
    Architecture, ArtifactKind, ArtifactMeasurement, Channel, Checkpoint, CheckpointStore,
    CheckpointWriteError, Decision, MANIFEST_BYTES, MAX_ARTIFACT_BYTES, MAX_LIFETIME_SECONDS,
    MAX_SIGNATURE_BYTES, ManifestAuthenticator, Offer, PREVIEW_MANIFEST_BYTES, Platform, Policy,
    Reject, ReleaseVersion, Target, Version,
};

const TARGET: Target = Target {
    platform: Platform::Linux,
    architecture: Architecture::X86_64,
    channel: Channel::Stable,
    artifact: ArtifactKind::Deb,
};
const PREVIEW_TARGET: Target = Target {
    channel: Channel::Preview,
    ..TARGET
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

fn preview(base: Version, ordinal: u32) -> ReleaseVersion {
    ReleaseVersion::Preview(base, NonZeroU32::new(ordinal).unwrap())
}

fn preview_manifest(seq: u64, base: Version, ordinal: u32) -> [u8; PREVIEW_MANIFEST_BYTES] {
    let mut b = [0; PREVIEW_MANIFEST_BYTES];
    b[..MANIFEST_BYTES].copy_from_slice(&manifest(seq, base));
    b[..8].copy_from_slice(b"SYMUPD2\0");
    b[10] = 2;
    b[MANIFEST_BYTES..].copy_from_slice(&ordinal.to_be_bytes());
    b
}

struct FixtureOnly(Vec<Vec<u8>>);

impl FixtureOnly {
    fn from_payloads<T: AsRef<[u8]>>(payloads: impl IntoIterator<Item = T>) -> Self {
        Self(payloads.into_iter().map(|p| p.as_ref().to_vec()).collect())
    }
}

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
        Stable(INSTALLED),
        None,
        FixtureOnly::from_payloads(input),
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
        Policy::new(TARGET, Stable(INSTALLED), None, (), FixtureStore::default()).unwrap();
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
        Stable(LATER)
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
        Stable(INSTALLED),
        None,
        PanicIfUsed,
        FixtureStore::default(),
    )
    .unwrap();
    let m = manifest(10, LATER);
    let mut appended = m.to_vec();
    appended.push(0);
    let preview = preview_manifest(10, LATER, 2);
    let mut appended_preview = preview.to_vec();
    appended_preview.push(0);
    for invalid in [
        &m[..MANIFEST_BYTES - 1],
        appended.as_slice(),
        &preview[..PREVIEW_MANIFEST_BYTES - 1],
        appended_preview.as_slice(),
    ] {
        assert_eq!(
            policy.evaluate(invalid, SIGNATURE, NOW),
            Err(Reject::PayloadLength)
        );
    }
    for payload in [m.as_slice(), preview.as_slice()] {
        for invalid in [&[][..], &[0; MAX_SIGNATURE_BYTES + 1][..]] {
            assert_eq!(
                policy.evaluate(payload, invalid, NOW),
                Err(Reject::SignatureLength)
            );
        }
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
    for (index, value) in [(9, 2), (11, 2)] {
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
        Stable(INSTALLED),
        None,
        FixtureOnly::from_payloads([windows]),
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
        Stable(INSTALLED),
        Some(c),
        FixtureOnly::from_payloads([accepted, low_seq, same_seq, low_version, refresh]),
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
        version: Stable(LATER),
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
            Policy::new(
                TARGET,
                Stable(INSTALLED),
                Some(bad),
                (),
                FixtureStore::default()
            ),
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
            Stable(INSTALLED),
            None,
            FixtureOnly::from_payloads([first, second]),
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
fn lost_acknowledgement_after_commit_preserves_high_water_on_reload() {
    use std::cell::Cell;

    struct Shared<'a>(&'a Cell<(Option<Checkpoint>, usize)>);

    impl CheckpointStore for Shared<'_> {
        fn compare_and_store(
            &mut self,
            expected: Option<Checkpoint>,
            next: Checkpoint,
        ) -> Result<(), CheckpointWriteError> {
            let (observed, attempts) = self.0.get();
            let attempts = attempts + 1;
            self.0.set((observed, attempts));
            if observed != expected {
                return Err(CheckpointWriteError::Conflict);
            }
            // Update shared synthetic storage before losing the acknowledgement.
            self.0.set((Some(next), attempts));
            if next.sequence == 11 {
                return Err(CheckpointWriteError::Unavailable);
            }
            Ok(())
        }
    }

    let first = manifest(10, LATER);
    let changed = ArtifactMeasurement {
        bytes: ARTIFACT.bytes + 1,
        sha256: [0x6b; 32],
    };
    let mut second = manifest(11, FUTURE_VERSION);
    put_word(&mut second, 42, changed.bytes);
    second[50..].copy_from_slice(&changed.sha256);
    let mut fresh = second;
    put_word(&mut fresh, 18, 12);

    let shared = Cell::new((None, 0));
    let open = || {
        Policy::new(
            TARGET,
            Stable(INSTALLED),
            shared.get().0,
            FixtureOnly::from_payloads([first, second, fresh]),
            Shared(&shared),
        )
        .unwrap()
    };

    let mut interrupted = open();
    let old_offer = available(interrupted.evaluate(&first, SIGNATURE, NOW));
    let old_record = interrupted.checkpoint().unwrap();
    assert_eq!(shared.get(), (Some(old_record), 1));

    assert_eq!(
        interrupted.evaluate(&second, SIGNATURE, NOW + 1),
        Err(Reject::CheckpointWrite(CheckpointWriteError::Unavailable))
    );
    let retained = Checkpoint {
        target: TARGET,
        sequence: 11,
        version: Stable(FUTURE_VERSION),
        artifact: changed,
        checked_at: NOW + 1,
    };
    assert_eq!(shared.get(), (Some(retained), 2));
    assert_eq!(interrupted.checkpoint(), Some(old_record));
    assert_eq!(
        interrupted.match_artifact_measurement(&old_offer, ARTIFACT, NOW + 2),
        Err(Reject::ReloadRequired)
    );
    assert_eq!(
        interrupted.evaluate(&fresh, SIGNATURE, NOW + 2),
        Err(Reject::ReloadRequired)
    );
    assert_eq!(shared.get(), (Some(retained), 2));
    drop(interrupted);

    let mut restarted = open();
    assert_eq!(restarted.checkpoint(), Some(retained));
    assert_eq!(
        restarted.evaluate(&second, SIGNATURE, NOW + 2),
        Err(Reject::Replay)
    );
    assert_eq!(
        restarted.evaluate(&first, SIGNATURE, NOW + 2),
        Err(Reject::SequenceRollback)
    );
    assert_eq!(
        restarted.match_artifact_measurement(&old_offer, ARTIFACT, NOW + 2),
        Err(Reject::StaleOffer)
    );
    assert_eq!(shared.get(), (Some(retained), 2));

    let fresh_offer = available(restarted.evaluate(&fresh, SIGNATURE, NOW + 3));
    let next = Checkpoint {
        sequence: 12,
        checked_at: NOW + 3,
        ..retained
    };
    assert_eq!(restarted.checkpoint(), Some(next));
    assert_eq!(shared.get(), (Some(next), 3));
    assert_eq!(
        restarted.match_artifact_measurement(&fresh_offer, changed, NOW + 3),
        Ok(())
    );
    assert_eq!(shared.get(), (Some(next), 3));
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
        Stable(INSTALLED),
        None,
        FixtureOnly::from_payloads([first]),
        store.clone(),
    )
    .unwrap();
    let mut right = Policy::new(
        TARGET,
        Stable(INSTALLED),
        None,
        FixtureOnly::from_payloads([second]),
        store.clone(),
    )
    .unwrap();
    let winner = available(right.evaluate(&second, SIGNATURE, NOW));
    assert_eq!(winner.version(), Stable(FUTURE_VERSION));
    assert_eq!(
        left.evaluate(&first, SIGNATURE, NOW),
        Err(Reject::CheckpointWrite(CheckpointWriteError::Conflict))
    );
    assert_eq!(left.checkpoint(), None);
    assert_eq!(store.0.get(), right.checkpoint());
}

#[test]
fn matching_measurement_does_not_prove_shared_checkpoint_freshness() {
    use std::cell::Cell;

    struct Shared<'a>(&'a Cell<(Option<Checkpoint>, usize)>);
    impl CheckpointStore for Shared<'_> {
        fn compare_and_store(
            &mut self,
            expected: Option<Checkpoint>,
            next: Checkpoint,
        ) -> Result<(), CheckpointWriteError> {
            let (observed, writes) = self.0.get();
            if observed != expected {
                return Err(CheckpointWriteError::Conflict);
            }
            self.0.set((Some(next), writes + 1));
            Ok(())
        }
    }

    let first = manifest(10, LATER);
    let newest_measurement = ArtifactMeasurement {
        bytes: ARTIFACT.bytes + 1,
        sha256: [0x6b; 32],
    };
    let mut newer = manifest(11, FUTURE_VERSION);
    put_word(&mut newer, 42, newest_measurement.bytes);
    newer[50..].copy_from_slice(&newest_measurement.sha256);
    let durable = Cell::new((None, 0));
    let open = || {
        Policy::new(
            TARGET,
            Stable(INSTALLED),
            durable.get().0,
            FixtureOnly::from_payloads([first, newer]),
            Shared(&durable),
        )
        .unwrap()
    };

    let mut left = open();
    let old_offer = available(left.evaluate(&first, SIGNATURE, NOW));
    let old_checkpoint = left.checkpoint().unwrap();
    assert_eq!(old_checkpoint.sequence, 10);
    assert_eq!(durable.get(), (Some(old_checkpoint), 1));
    assert_eq!(
        left.match_artifact_measurement(&old_offer, ARTIFACT, NOW),
        Ok(())
    );

    let mut right = open();
    let new_offer = available(right.evaluate(&newer, SIGNATURE, NOW + 1));
    let new_checkpoint = right.checkpoint().unwrap();
    assert_eq!(new_checkpoint.sequence, 11);
    assert_eq!(new_checkpoint.artifact, newest_measurement);

    // The still-live left instance never writes again. This equality result
    // is local, not install eligibility or evidence of authoritative freshness.
    // Replace this characterization when a serialized, authoritative handoff
    // exists; that future layer must not accept the superseded offer.
    assert_eq!(
        left.match_artifact_measurement(&old_offer, ARTIFACT, NOW + 2),
        Ok(())
    );
    assert_eq!(left.checkpoint(), Some(old_checkpoint));
    assert_eq!(durable.get(), (Some(new_checkpoint), 2));

    assert_eq!(
        right.match_artifact_measurement(&old_offer, ARTIFACT, NOW + 2),
        Err(Reject::StaleOffer)
    );
    assert_eq!(
        right.match_artifact_measurement(&new_offer, newest_measurement, NOW + 2),
        Ok(())
    );
    let mut reopened = open();
    assert_eq!(reopened.checkpoint(), Some(new_checkpoint));
    assert_eq!(
        reopened.match_artifact_measurement(&old_offer, ARTIFACT, NOW + 2),
        Err(Reject::StaleOffer)
    );
    assert_eq!(durable.get(), (Some(new_checkpoint), 2));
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
            FixtureOnly::from_payloads([ten, older, expired, fresh, current, downgrade]),
            store.clone(),
        )
        .unwrap()
    };

    let mut first = reopen(Stable(app_1_0));
    let offer = available(first.evaluate(&ten, SIGNATURE, NOW));
    assert_eq!(offer.version(), Stable(app_1_1));
    let accepted = store.0.get().unwrap();
    assert_eq!((accepted.sequence, accepted.version), (10, Stable(app_1_1)));
    drop(first);

    let mut restarted = reopen(Stable(app_1_0));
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
    assert_eq!(retry.version(), Stable(app_1_1));
    assert_eq!(retry.expires_at(), EXPIRES + 2);
    assert_eq!(store.0.get().unwrap().sequence, 12);
    drop(restarted);

    // Simulate the observed installed version only; nothing is installed here.
    let mut upgraded = reopen(Stable(app_1_1));
    assert_eq!(
        upgraded.evaluate(&current, SIGNATURE, NOW + 3),
        Ok(Decision::NoUpdate)
    );
    let high_water = store.0.get().unwrap();
    assert_eq!(
        (high_water.sequence, high_water.version),
        (13, Stable(app_1_1))
    );
    drop(upgraded);

    let mut rolled_back_app = reopen(Stable(app_1_0));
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
    let preview_payload = preview_manifest(10, LATER, 1);
    let mut appimage_payload = primary_manifest;
    appimage_payload[11] = 2;
    let scopes = [
        (
            PREVIEW_TARGET,
            preview_payload.as_slice(),
            preview(INSTALLED, 1),
            preview(LATER, 1),
        ),
        (
            Target {
                artifact: ArtifactKind::AppImage,
                ..TARGET
            },
            appimage_payload.as_slice(),
            Stable(INSTALLED),
            Stable(LATER),
        ),
    ];

    for (secondary_target, secondary_manifest, installed, release) in scopes {
        // Both records describe the same base version, timing, length and digest.
        let mut primary = policy(&[primary_manifest]);
        let mut secondary = Policy::new(
            secondary_target,
            installed,
            None,
            FixtureOnly::from_payloads([secondary_manifest]),
            FixtureStore::default(),
        )
        .unwrap();
        let primary_offer = available(primary.evaluate(&primary_manifest, SIGNATURE, NOW));
        let secondary_offer = available(secondary.evaluate(secondary_manifest, SIGNATURE, NOW));
        let primary_checkpoint = primary.checkpoint().unwrap();
        let secondary_checkpoint = secondary.checkpoint().unwrap();
        assert_eq!(primary_checkpoint.target, TARGET);
        assert_eq!(secondary_checkpoint.target, secondary_target);
        assert_eq!(primary_checkpoint.sequence, secondary_checkpoint.sequence);
        assert_eq!(primary_offer.version(), Stable(LATER));
        assert_eq!(secondary_offer.version(), release);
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
            Stable(INSTALLED),
            store.0.get().0,
            FixtureOnly::from_payloads([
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
    assert_eq!(retry.version(), Stable(LATER));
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
    assert_eq!(accepted_newer.version(), Stable(FUTURE_VERSION));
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

#[test]
fn stable_v1_keeps_the_exact_existing_bytes() {
    let payload = manifest(10, LATER);
    let prefix: [u8; 50] = [
        83, 89, 77, 85, 80, 68, 49, 0, 1, 1, 1, 1, 0, 1, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 10, 0, 0,
        0, 0, 0, 0, 3, 232, 0, 0, 0, 0, 0, 0, 4, 76, 0, 0, 0, 0, 0, 0, 0, 123,
    ];
    assert_eq!(payload.len(), 82);
    assert_eq!(payload[..50], prefix);
    assert_eq!(payload[50..], ARTIFACT.sha256);
    assert_eq!(
        available(policy(&[payload]).evaluate(&payload, SIGNATURE, NOW)).version(),
        Stable(LATER)
    );
}

#[test]
fn preview_wire_cannot_alias_v1_or_bypass_exact_byte_authentication() {
    let stable = manifest(10, LATER);
    let p2 = preview_manifest(10, LATER, 2);
    let p10 = preview_manifest(10, LATER, 10);
    let max = preview_manifest(10, LATER, u32::MAX);
    assert_eq!(&p2[..8], b"SYMUPD2\0");
    assert_eq!(&p2[82..], &[0, 0, 0, 2]);
    assert_eq!(&p10[82..], &[0, 0, 0, 10]);
    assert_eq!(&max[82..], &[255; 4]);

    let mut old_preview = stable;
    old_preview[10] = 2;
    let mut wrongly_stable = p2;
    wrongly_stable[10] = 1;
    let zero = preview_manifest(10, LATER, 0);
    let mut padded_v1 = [0; PREVIEW_MANIFEST_BYTES];
    padded_v1[..MANIFEST_BYTES].copy_from_slice(&stable);
    let truncated = &p2[..MANIFEST_BYTES];
    let auth = FixtureOnly::from_payloads([
        stable.as_slice(),
        old_preview.as_slice(),
        wrongly_stable.as_slice(),
        zero.as_slice(),
        padded_v1.as_slice(),
        truncated,
        p2.as_slice(),
    ]);
    let mut preview_policy = Policy::new(
        PREVIEW_TARGET,
        preview(INSTALLED, 1),
        None,
        auth,
        FixtureStore::default(),
    )
    .unwrap();
    for (payload, reject) in [
        (stable.as_slice(), Reject::TargetMismatch),
        (old_preview.as_slice(), Reject::UnsupportedVersionEncoding),
        (
            wrongly_stable.as_slice(),
            Reject::UnsupportedVersionEncoding,
        ),
        (zero.as_slice(), Reject::Malformed),
        (padded_v1.as_slice(), Reject::Malformed),
        (truncated, Reject::Malformed),
        (p10.as_slice(), Reject::Unauthenticated),
    ] {
        assert_eq!(
            preview_policy.evaluate(payload, SIGNATURE, NOW),
            Err(reject)
        );
        assert_eq!(preview_policy.checkpoint(), None);
    }
    assert_eq!(
        available(preview_policy.evaluate(&p2, SIGNATURE, NOW)).version(),
        preview(LATER, 2)
    );

    let mut stable_policy = Policy::new(
        TARGET,
        Stable(INSTALLED),
        None,
        FixtureOnly::from_payloads([p2.as_slice(), old_preview.as_slice()]),
        FixtureStore::default(),
    )
    .unwrap();
    assert_eq!(
        stable_policy.evaluate(&p2, SIGNATURE, NOW),
        Err(Reject::TargetMismatch)
    );
    assert_eq!(
        stable_policy.evaluate(&old_preview, SIGNATURE, NOW),
        Err(Reject::UnsupportedVersionEncoding)
    );
    assert_eq!(stable_policy.checkpoint(), None);

    let mut max_policy = Policy::new(
        PREVIEW_TARGET,
        preview(INSTALLED, 1),
        None,
        FixtureOnly::from_payloads([max]),
        FixtureStore::default(),
    )
    .unwrap();
    assert_eq!(
        available(max_policy.evaluate(&max, SIGNATURE, NOW)).version(),
        preview(LATER, u32::MAX)
    );
}

#[test]
fn preview_order_and_immutable_artifact_binding_survive_restart() {
    let one = preview_manifest(10, LATER, 1);
    let mut two = preview_manifest(11, LATER, 2);
    two[50] ^= 1;
    let mut ten = preview_manifest(12, LATER, 10);
    let ten_artifact = ArtifactMeasurement {
        bytes: ARTIFACT.bytes + 1,
        sha256: [0x3c; 32],
    };
    ten[42..50].copy_from_slice(&ten_artifact.bytes.to_be_bytes());
    ten[50..82].copy_from_slice(&ten_artifact.sha256);
    let installed = preview(INSTALLED, u32::MAX);
    let mut first = Policy::new(
        PREVIEW_TARGET,
        installed,
        None,
        FixtureOnly::from_payloads([one, two, ten]),
        FixtureStore::default(),
    )
    .unwrap();
    for (payload, ordinal) in [(&one, 1), (&two, 2)] {
        assert_eq!(
            available(first.evaluate(payload, SIGNATURE, NOW)).version(),
            preview(LATER, ordinal)
        );
    }
    let offer = available(first.evaluate(&ten, SIGNATURE, NOW + 1));
    assert_eq!(offer.version(), preview(LATER, 10));
    let checkpoint = first.checkpoint().unwrap();
    assert_eq!(checkpoint.artifact, ten_artifact);
    assert_eq!(checkpoint.version, preview(LATER, 10));
    drop(first);

    let mut lower = two;
    lower[18..26].copy_from_slice(&13u64.to_be_bytes());
    let mut wrong_digest = ten;
    wrong_digest[18..26].copy_from_slice(&14u64.to_be_bytes());
    wrong_digest[50] ^= 1;
    let mut wrong_size = ten;
    wrong_size[18..26].copy_from_slice(&15u64.to_be_bytes());
    wrong_size[42..50].copy_from_slice(&(ten_artifact.bytes + 1).to_be_bytes());
    let mut fresh = ten;
    fresh[18..26].copy_from_slice(&16u64.to_be_bytes());
    fresh[26..34].copy_from_slice(&(NOW + 3).to_be_bytes());
    fresh[34..42].copy_from_slice(&(EXPIRES + 3).to_be_bytes());
    let mut expired = fresh;
    expired[18..26].copy_from_slice(&17u64.to_be_bytes());
    expired[34..42].copy_from_slice(&(NOW + 4).to_be_bytes());
    let stable = manifest(18, LATER);
    let mut legacy_preview = stable;
    legacy_preview[10] = 2;

    let mut restarted = Policy::new(
        PREVIEW_TARGET,
        installed,
        Some(checkpoint),
        FixtureOnly::from_payloads([
            ten.as_slice(),
            lower.as_slice(),
            wrong_digest.as_slice(),
            wrong_size.as_slice(),
            fresh.as_slice(),
            expired.as_slice(),
            stable.as_slice(),
            legacy_preview.as_slice(),
        ]),
        FixtureStore(Some(checkpoint)),
    )
    .unwrap();
    assert_eq!(
        restarted.match_artifact_measurement(&offer, ten_artifact, NOW + 2),
        Err(Reject::StaleOffer)
    );
    for (payload, reject) in [
        (ten, Reject::Replay),
        (lower, Reject::VersionRollback),
        (wrong_digest, Reject::ArtifactIdentityConflict),
        (wrong_size, Reject::ArtifactIdentityConflict),
    ] {
        assert_eq!(
            restarted.evaluate(&payload, SIGNATURE, NOW + 2),
            Err(reject)
        );
        assert_eq!(restarted.checkpoint(), Some(checkpoint));
    }
    assert_eq!(
        restarted.evaluate(&stable, SIGNATURE, NOW + 2),
        Err(Reject::TargetMismatch)
    );
    assert_eq!(
        restarted.evaluate(&legacy_preview, SIGNATURE, NOW + 2),
        Err(Reject::UnsupportedVersionEncoding)
    );
    assert_eq!(restarted.checkpoint(), Some(checkpoint));
    let retry = available(restarted.evaluate(&fresh, SIGNATURE, NOW + 3));
    assert_eq!(retry.version(), preview(LATER, 10));
    assert_eq!(retry.expires_at(), EXPIRES + 3);
    assert_eq!(
        restarted.match_artifact_measurement(&retry, ten_artifact, NOW + 3),
        Ok(())
    );
    let accepted = restarted.checkpoint().unwrap();
    assert_eq!(accepted.sequence, 16);
    assert_eq!(accepted.artifact, ten_artifact);
    assert_eq!(
        restarted.evaluate(&expired, SIGNATURE, NOW + 4),
        Err(Reject::Expired)
    );
    assert_eq!(restarted.checkpoint(), Some(accepted));
}

#[test]
fn installed_and_checkpoint_versions_must_explicitly_match_their_channel() {
    for (target, installed) in [(PREVIEW_TARGET, Stable(LATER)), (TARGET, preview(LATER, 2))] {
        assert!(matches!(
            Policy::new(target, installed, None, (), FixtureStore::default()),
            Err(Reject::InvalidInstalledVersion)
        ));
    }
    let target = Target {
        platform: Platform::Windows,
        ..PREVIEW_TARGET
    };
    assert!(matches!(
        Policy::new(target, preview(LATER, 2), None, (), FixtureStore::default()),
        Err(Reject::InvalidTarget)
    ));
    for (target, installed, wrong) in [
        (PREVIEW_TARGET, preview(LATER, 2), Stable(LATER)),
        (TARGET, Stable(LATER), preview(LATER, 2)),
    ] {
        let checkpoint = Checkpoint {
            target,
            sequence: 7,
            version: wrong,
            artifact: ARTIFACT,
            checked_at: NOW,
        };
        assert!(matches!(
            Policy::new(
                target,
                installed,
                Some(checkpoint),
                (),
                FixtureStore(Some(checkpoint))
            ),
            Err(Reject::InvalidCheckpoint)
        ));
    }

    let lower = preview_manifest(20, LATER, 1);
    let installed = preview_manifest(21, LATER, 2);
    let higher = preview_manifest(22, LATER, 10);
    let mut policy = Policy::new(
        PREVIEW_TARGET,
        preview(LATER, 2),
        None,
        FixtureOnly::from_payloads([lower, installed, higher]),
        FixtureStore::default(),
    )
    .unwrap();
    for (payload, ordinal) in [(&lower, 1), (&installed, 2)] {
        assert_eq!(
            policy.evaluate(payload, SIGNATURE, NOW),
            Ok(Decision::NoUpdate)
        );
        assert_eq!(
            policy.checkpoint().unwrap().version,
            preview(LATER, ordinal)
        );
    }
    assert_eq!(
        available(policy.evaluate(&higher, SIGNATURE, NOW)).version(),
        preview(LATER, 10)
    );
}
