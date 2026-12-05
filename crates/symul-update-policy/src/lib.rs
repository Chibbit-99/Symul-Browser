#![forbid(unsafe_code)]

//! Offline policy for an in-app **update available** notice. Never authorizes installation.

use std::{cmp::Ordering, num::NonZeroU32};

const STABLE_MAGIC: &[u8; 8] = b"SYMUPD1\0";
const PREVIEW_MAGIC: &[u8; 8] = b"SYMUPD2\0";

/// Exact byte count for the experimental stable v1 signed payload.
pub const MANIFEST_BYTES: usize = 82;
/// Exact byte count for the experimental preview v2 signed payload.
pub const PREVIEW_MANIFEST_BYTES: usize = 86;
/// Maximum detached signature envelope the trust adapter may receive.
pub const MAX_SIGNATURE_BYTES: usize = 4_096;
/// Maximum signed metadata lifetime in seconds; timestamps use Unix time.
pub const MAX_LIFETIME_SECONDS: u64 = 7 * 24 * 60 * 60;
/// 2 GiB: a policy bound, not an allocation or an expected package size.
pub const MAX_ARTIFACT_BYTES: u64 = 2 * 1024 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct Version(pub u16, pub u16, pub u16);

/// Exact release version within a channel. Metadata sequence is independent.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReleaseVersion {
    Stable(Version),
    Preview(Version, NonZeroU32),
}

impl ReleaseVersion {
    fn channel(self) -> Channel {
        match self {
            Self::Stable(_) => Channel::Stable,
            Self::Preview(..) => Channel::Preview,
        }
    }

    fn compare_within_channel(self, other: Self) -> Option<Ordering> {
        match (self, other) {
            (Self::Stable(left), Self::Stable(right)) => Some(left.cmp(&right)),
            (Self::Preview(lb, ln), Self::Preview(rb, rn)) => Some((lb, ln).cmp(&(rb, rn))),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Platform {
    Linux,
    Windows,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Architecture {
    X86_64,
    Aarch64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Channel {
    Stable,
    Preview,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ArtifactKind {
    Deb,
    AppImage,
    WindowsExe,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Target {
    pub platform: Platform,
    pub architecture: Architecture,
    pub channel: Channel,
    pub artifact: ArtifactKind,
}

impl Target {
    fn coherent(self) -> bool {
        matches!(
            (self.platform, self.artifact),
            (Platform::Linux, ArtifactKind::Deb | ArtifactKind::AppImage)
                | (Platform::Windows, ArtifactKind::WindowsExe)
        )
    }
}

/// Atomically persist this exact scoped state in the future trusted host.
/// The artifact binding is mandatory for an initialized checkpoint.
/// Never load a checkpoint directly from a feed, URL, or downloaded artifact.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Checkpoint {
    pub target: Target,
    pub sequence: u64,
    pub version: ReleaseVersion,
    pub artifact: ArtifactMeasurement,
    pub checked_at: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Reject {
    InvalidTarget,
    InvalidInstalledVersion,
    InvalidCheckpoint,
    CheckpointWrite(CheckpointWriteError),
    ReloadRequired,
    PayloadLength,
    SignatureLength,
    Unauthenticated,
    Malformed,
    UnsupportedVersionEncoding,
    TargetMismatch,
    UntrustedClock,
    ClockRollback,
    NotYetValid,
    Expired,
    InvalidLifetime,
    InvalidArtifact,
    SequenceRollback,
    Replay,
    VersionRollback,
    ArtifactIdentityConflict,
    StaleOffer,
    ArtifactMismatch,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CheckpointWriteError {
    Conflict,
    Unavailable,
}

/// Host persistence boundary. Perform a durable, atomic compare-and-store of complete scoped
/// checkpoints. `None` means a legitimately uninitialized scope, not a corrupt/lost record.
/// Return an error for every uncertain or conflicting write. No implementation ships here.
pub trait CheckpointStore {
    fn compare_and_store(
        &mut self,
        expected: Option<Checkpoint>,
        next: Checkpoint,
    ) -> Result<(), CheckpointWriteError>;
}

/// Implement only in a reviewed, locally configured trust adapter. The implementation must
/// authenticate these exact bytes for the Symul release role using pre-established trust.
/// No implementation is shipped by this crate; `()` is the fail-closed placeholder.
pub trait ManifestAuthenticator {
    fn authenticate(&self, exact_manifest: &[u8], detached_signature: &[u8]) -> bool;
}

impl ManifestAuthenticator for () {
    fn authenticate(&self, _: &[u8], _: &[u8]) -> bool {
        false
    }
}

/// Metadata obtained by an independent SHA-256 and byte-count calculation over the same
/// artifact. These are observations, not proof that the calculation or artifact is trusted.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ArtifactMeasurement {
    pub bytes: u64,
    pub sha256: [u8; 32],
}

impl ArtifactMeasurement {
    fn is_valid(self) -> bool {
        (1..=MAX_ARTIFACT_BYTES).contains(&self.bytes) && self.sha256 != [0; 32]
    }
}

/// Evidence for a notice only; deliberately contains no URL, filename, or execution authority.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Offer {
    target: Target,
    version: ReleaseVersion,
    sequence: u64,
    expires_at: u64,
    checked_at: u64,
    artifact: ArtifactMeasurement,
}

impl Offer {
    pub fn version(self) -> ReleaseVersion {
        self.version
    }

    pub fn expires_at(self) -> u64 {
        self.expires_at
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Decision {
    Available(Offer),
    NoUpdate,
}

/// A single locally chosen target and its independent monotonic record.
pub struct Policy<A, S> {
    target: Target,
    installed: ReleaseVersion,
    authenticator: A,
    store: S,
    checkpoint: Option<Checkpoint>,
    session_clock_floor: u64,
    reload_required: bool,
    current: Option<Offer>,
}

impl<A: ManifestAuthenticator, S: CheckpointStore> Policy<A, S> {
    /// Supply only a trusted checkpoint; `None` is a deliberate first-run input, not a
    /// recovery fallback for a missing/corrupt existing checkpoint. Both versions must be
    /// explicitly typed for the selected target channel.
    pub fn new(
        target: Target,
        installed: ReleaseVersion,
        checkpoint: Option<Checkpoint>,
        authenticator: A,
        store: S,
    ) -> Result<Self, Reject> {
        if !target.coherent() {
            return Err(Reject::InvalidTarget);
        }
        if installed.channel() != target.channel {
            return Err(Reject::InvalidInstalledVersion);
        }
        if checkpoint.is_some_and(|c| {
            c.target != target
                || c.version.channel() != target.channel
                || c.sequence == 0
                || c.checked_at == 0
                || !c.artifact.is_valid()
        }) {
            return Err(Reject::InvalidCheckpoint);
        }
        Ok(Self {
            target,
            installed,
            authenticator,
            store,
            checkpoint,
            session_clock_floor: checkpoint.map_or(0, |c| c.checked_at),
            reload_required: false,
            current: None,
        })
    }

    pub fn checkpoint(&self) -> Option<Checkpoint> {
        self.checkpoint
    }

    /// Authenticate the exact bytes before decoding. Neither decision is emitted until its
    /// complete checkpoint is durably stored by the injected adapter. Times are seconds from
    /// a locally trusted Unix-time source.
    pub fn evaluate(
        &mut self,
        payload: &[u8],
        signature: &[u8],
        trusted_now: u64,
    ) -> Result<Decision, Reject> {
        self.observe_clock(trusted_now)?;
        if !matches!(payload.len(), MANIFEST_BYTES | PREVIEW_MANIFEST_BYTES) {
            return Err(Reject::PayloadLength);
        }
        if signature.is_empty() || signature.len() > MAX_SIGNATURE_BYTES {
            return Err(Reject::SignatureLength);
        }
        if !self.authenticator.authenticate(payload, signature) {
            return Err(Reject::Unauthenticated);
        }
        let (issued_at, mut offer) = decode(payload)?;
        if offer.target != self.target {
            return Err(Reject::TargetMismatch);
        }
        validate_times(issued_at, offer.expires_at, trusted_now)?;
        if let Some(c) = self.checkpoint {
            if offer.sequence < c.sequence {
                return Err(Reject::SequenceRollback);
            }
            if offer.sequence == c.sequence {
                return Err(Reject::Replay);
            }
            let order = offer
                .version
                .compare_within_channel(c.version)
                .ok_or(Reject::InvalidCheckpoint)?;
            if order.is_lt() {
                return Err(Reject::VersionRollback);
            }
            if order.is_eq() && offer.artifact != c.artifact {
                return Err(Reject::ArtifactIdentityConflict);
            }
        }
        let newer_than_installed = offer
            .version
            .compare_within_channel(self.installed)
            .ok_or(Reject::InvalidInstalledVersion)?
            .is_gt();
        offer.checked_at = trusted_now;
        let next = Checkpoint {
            target: self.target,
            sequence: offer.sequence,
            version: offer.version,
            artifact: offer.artifact,
            checked_at: trusted_now,
        };
        if let Err(error) = self.store.compare_and_store(self.checkpoint, next) {
            self.current = None;
            self.reload_required = true;
            return Err(Reject::CheckpointWrite(error));
        }
        self.checkpoint = Some(next);
        if !newer_than_installed {
            self.current = None;
            return Ok(Decision::NoUpdate);
        }
        self.current = Some(offer);
        Ok(Decision::Available(offer))
    }

    /// Compare already measured facts over the whole artifact with the current, live offer.
    /// Success does not mark a file downloaded, authorize it to execute, or install anything.
    pub fn match_artifact_measurement(
        &mut self,
        offer: &Offer,
        measured: ArtifactMeasurement,
        trusted_now: u64,
    ) -> Result<(), Reject> {
        self.observe_clock(trusted_now)?;
        if self.current.as_ref() != Some(offer) {
            return Err(Reject::StaleOffer);
        }
        if trusted_now >= offer.expires_at {
            self.current = None;
            return Err(Reject::Expired);
        }
        if measured != offer.artifact {
            return Err(Reject::ArtifactMismatch);
        }
        Ok(())
    }

    fn observe_clock(&mut self, now: u64) -> Result<(), Reject> {
        if self.reload_required {
            return Err(Reject::ReloadRequired);
        }
        if now == 0 {
            self.current = None;
            return Err(Reject::UntrustedClock);
        }
        if now < self.session_clock_floor {
            self.current = None;
            return Err(Reject::ClockRollback);
        }
        self.session_clock_floor = now;
        Ok(())
    }
}

fn validate_times(issued_at: u64, expires_at: u64, now: u64) -> Result<(), Reject> {
    let lifetime = expires_at.checked_sub(issued_at);
    if issued_at == 0 || !matches!(lifetime, Some(1..=MAX_LIFETIME_SECONDS)) {
        return Err(Reject::InvalidLifetime);
    }
    if now < issued_at {
        return Err(Reject::NotYetValid);
    }
    if now >= expires_at {
        return Err(Reject::Expired);
    }
    Ok(())
}

fn decode(b: &[u8]) -> Result<(u64, Offer), Reject> {
    // No fields are inspected until the complete bounded payload has been authenticated.
    let wire_channel = match (b.len(), b.get(..8)) {
        (MANIFEST_BYTES, Some(header)) if header == STABLE_MAGIC => Channel::Stable,
        (PREVIEW_MANIFEST_BYTES, Some(header)) if header == PREVIEW_MAGIC => Channel::Preview,
        _ => return Err(Reject::Malformed),
    };
    let platform = match b[8] {
        1 => Platform::Linux,
        2 => Platform::Windows,
        _ => return Err(Reject::Malformed),
    };
    let architecture = match b[9] {
        1 => Architecture::X86_64,
        2 => Architecture::Aarch64,
        _ => return Err(Reject::Malformed),
    };
    let channel = match b[10] {
        1 => Channel::Stable,
        2 => Channel::Preview,
        _ => return Err(Reject::Malformed),
    };
    if channel != wire_channel {
        return Err(Reject::UnsupportedVersionEncoding);
    }
    let artifact = match b[11] {
        1 => ArtifactKind::Deb,
        2 => ArtifactKind::AppImage,
        3 => ArtifactKind::WindowsExe,
        _ => return Err(Reject::Malformed),
    };
    let target = Target {
        platform,
        architecture,
        channel,
        artifact,
    };
    let base = Version(
        u16::from_be_bytes([b[12], b[13]]),
        u16::from_be_bytes([b[14], b[15]]),
        u16::from_be_bytes([b[16], b[17]]),
    );
    let version = match channel {
        Channel::Stable => ReleaseVersion::Stable(base),
        Channel::Preview => {
            let ordinal = NonZeroU32::new(u32::from_be_bytes([b[82], b[83], b[84], b[85]]))
                .ok_or(Reject::Malformed)?;
            ReleaseVersion::Preview(base, ordinal)
        }
    };
    let sequence = word(b, 18);
    if !target.coherent() || sequence == 0 {
        return Err(Reject::Malformed);
    }
    let issued_at = word(b, 26);
    let expires_at = word(b, 34);
    let bytes = word(b, 42);
    let mut sha256 = [0; 32];
    sha256.copy_from_slice(&b[50..82]);
    let artifact = ArtifactMeasurement { bytes, sha256 };
    if !artifact.is_valid() {
        return Err(Reject::InvalidArtifact);
    }
    Ok((
        issued_at,
        Offer {
            target,
            version,
            sequence,
            expires_at,
            checked_at: 0,
            artifact,
        },
    ))
}

fn word(b: &[u8], start: usize) -> u64 {
    let mut bytes = [0; 8];
    bytes.copy_from_slice(&b[start..start + 8]);
    u64::from_be_bytes(bytes)
}
