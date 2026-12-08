# Symul offline update policy prototype

This standalone crate does **not** connect the browser to an update feed. It can evaluate an
authenticated manifest for an **update available** notice and compare two already measured
artifact properties. It contains no production signature or SHA-256 implementation, network
client, distribution key, installer, state storage, or main-app dependency. The built-in
unconfigured authenticator (`()`) rejects everything. There is no release wire compatibility
promise and no production auto-update or automatic installation.

## Trust boundary

- The caller configures one platform, architecture, channel and package kind from its trusted
  installed build, not from the remote payload. A scoped checkpoint contains the highest observed
  sequence, the exact typed release version and its artifact binding, and the most recent
  accepted check time. Fresh installs only may start with no checkpoint. Treat corrupted,
  missing-after-initialization, or wrong-scope state as a failure. The installed version and any
  checkpoint version must both explicitly identify the selected channel.
- The caller also provides a trustworthy current time and a reviewed release-role authenticator.
  Authenticate the exact signed bytes with pre-established release trust, not keys, algorithms,
  or claimed fields selected by the untrusted manifest. A forged or disallowed envelope must
  return false. The synthetic test adapter is not cryptographic and must never ship.
- The policy bounds payload and envelope sizes before invoking the authenticator. It decodes only
  authenticated payloads, without dynamic allocations, and requires a coherent exact target.
  Unsupported codes, ambiguous lengths, future issuance, expired metadata, clock rollback
  relative to the persisted checkpoint and the highest sample observed this session, and
  repeated/older sequences fail. A higher sequence cannot offer
  a version below the observed high-water mark. The installed version or older produces no notice
  but still records a valid high-water decision, so it cannot enable replay of earlier metadata.
  A same-version refresh can reoffer a version newer than the installed one only when the
  digest and length also match the stored artifact. A bad time sample or observed expiry clears
  a current offer on the artifact-comparison path.
- The store adapter must durably compare-and-store the complete scoped checkpoint before the
  policy returns either an offer or `NoUpdate`. A failed, conflicting, or ambiguous write never
  exposes the new decision; it revokes the old in-memory offer and requires the host to reload
  trusted state before trying again. The adapter must distinguish uninitialized state from an
  unreadable record and keep the record across upgrades/restarts. A restart never reconstructs
  an offer. Use a single active notice session per scoped checkpoint; the commit CAS protects
  writes, but does not keep multiple processes' notice caches aligned.
- A clock floor is maintained in memory, including samples from rejected requests; the durable
  floor is the most recent accepted checkpoint time. This bounds simple rollback/replay but
  cannot prove a clock supplied by the host is correct or stop a frozen feed before its authentic
  expiry. Supplying fabricated time or replacing the trusted on-disk state defeats those checks.
- Match the exact byte count and SHA-256 of the entire artifact using an independent trusted
  measurement engine. The crate compares those facts; it does not read/hash files, guard against
  replacing a file after measurement, authenticate platform signatures, or authorize execution.

**Restart before manual download:** A restarted session retains the scoped checkpoint but not its
in-memory offer. Equal or lower metadata sequences cannot re-create the offer. If the app version
remains eligible, the same version can be reoffered by freshly authenticated, unexpired metadata
with a higher sequence and the same artifact. Installing or reverting the app must not erase the
checkpoint or lower its recorded version. The integration test simulates multiple sessions with a shared in-memory
checkpoint fixture; it does not prove persistent storage, signatures, download, or rollback on an
installed app.

## Fixed synthetic payload formats

All numbers are unsigned, big-endian; arrays are byte-exact. The detached signature is an opaque
nonempty byte string no larger than 4,096 bytes, with its semantics defined by the authenticator.
These codes describe a local policy target, **not** a claim that a build or installer exists.
Only two exact header/length/channel combinations are recognized: the original 82-byte v1
stable payload, and the 86-byte v2 preview payload. The authenticator receives every payload
byte, including the ordinal on v2, before any field is decoded.

| Byte range | Field |
| --- | --- |
| 0–7 | Format and application discriminator: ASCII `SYMUPD1` (stable) or `SYMUPD2` (preview), then NUL |
| 8 | OS: 1 Linux, 2 Windows |
| 9 | Architecture: 1 x86-64, 2 AArch64 |
| 10 | Exact matching channel: 1 stable for v1, 2 preview for v2 |
| 11 | Package: 1 deb, 2 AppImage (Linux only); 3 exe (Windows only) |
| 12–17 | Base version: three ordered `u16` values |
| 18–25 | Nonzero monotonically increasing metadata sequence, `u64` |
| 26–33 | Positive Unix issuance time in seconds, `u64` |
| 34–41 | Exclusive Unix expiry in seconds, `u64`, up to seven days after issuance |
| 42–49 | Exact byte count, `u64`, from 1 byte to 2 GiB |
| 50–81 | SHA-256, 32 bytes, not all zero |
| 82–85 | **v2 preview only:** nonzero `u32` ordinal; absent in v1 |

The preview version orders the base tuple first, then the ordinal numerically: for the same
base, `.1 < .2 < .10`. Sequence is independent of version or ordinal. Filling or removing bytes
cannot convert the other format; old v1 inputs with a preview channel have no ordinal and are
rejected, even with a valid authenticator. They cannot bootstrap a typed preview checkpoint.
A stable record cannot satisfy a preview policy or vice versa. There is no implicit channel
migration, filename parser, or default preview ordinal. The disconnected crate has never
shipped a checkpoint codec or store, so this change adds no state-file migration.

## Gates before real delivery

1. Choose a maintained verifier and a distribution trust model. Prefer an established update
   framework such as [TUF](https://theupdateframework.github.io/specification/latest/) instead of
   publishing this prototype format as a custom secure update protocol. Document initial trusted
   root, separation of release roles/keys, rotation/revocation, and compromise recovery; add
   authentic signed/invalid metadata vectors. Decide crash-safe state persistence and trusted
   clock behavior, and actually exercise interruption, replay, freeze, and recovery.
2. Once separately authorized, prove non-publishing CI stages reproducible versioned artifacts
   with notices, checksums and required platform signatures. Verify actual install/launch on
   Windows and Debian/Ubuntu; a compiled executable or a passing portable check is not that proof.
3. Add an explicit manual-download flow first. Bind authenticated target metadata to an exact
   release asset; cap downloads, verify the whole artifact and platform signature with audited
   libraries, and ensure the file verified is the file handed to the OS. Releases/checksums or
   HTTPS alone do not replace authenticated update metadata. Do not enable an updater until
   those gates pass and the owner approves it.

### Restart activation and profile rollback gate (not implemented)

Even when a reviewed updater has authenticated the metadata and verified the
exact candidate bytes, staging is not proof it can replace the working
installation. Retain the last verified payload and its
readable normal profile generation as a pair. If the candidate needs an
incompatible profile-format change, trial it without changing that profile:
use an isolated disposable or separately staged generation. Do not select the
new payload/profile pair until the exact candidate reports native readiness
and the matching new profile is verified readable. A successful spawn, file
copy or notice is not readiness. An interrupted or ambiguous handoff must
never select a mixed pair. Fall back only to the independently verified last
working pair, or stop for recovery if no verified pair remains.

Keep the authenticated metadata high-water checkpoint separate from both
profile generations and installed versions. Falling back may select the
previous payload and readable profile, but must not restore an earlier
checkpoint or let already accepted metadata become fresh again.

On ordinary-user Linux and standard-user Windows, separately exercise both
directions with the approved native install and synthetic disposable normal
profiles. First, witness the candidate's exact owned native window render a
fixed local fixture, the matching new profile read its fixture records, and
normal close. Relaunch and confirm the new pair. Then repeat from the previous
pair, interrupt that same trial after spawn but before readiness, and
on restart verify the last working payload opens the unchanged previous
profile. In both cases verify the metadata checkpoint does not move backward;
after fallback, replay must remain rejected. A planned fixture is not
evidence: there is no restart activation/staging selector, native acceptance
test, real profile migration, signer or release supplied by this crate.

## Suggested local verification

From the repository root, on a machine with Rust 1.85 or newer:

```sh
cargo fmt --manifest-path crates/symul-update-policy/Cargo.toml --all -- --check
cargo clippy --manifest-path crates/symul-update-policy/Cargo.toml --offline --locked --all-targets -- -D warnings
cargo test --manifest-path crates/symul-update-policy/Cargo.toml --offline --locked
```

These tests are synthetic policy tests, not signature, release, download, install, or native
browser evidence.
