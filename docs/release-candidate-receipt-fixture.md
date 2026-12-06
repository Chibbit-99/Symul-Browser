# Offline candidate receipt fixture

This is a validation spec for distribution review, **not** a production receipt
format, update manifest, signature, trust judgment, or installer. Do not use
its fixture bytes, inputs or outcomes to authorize distribution. Keep it
separate from the Linux archive's internal `MANIFEST.json` and the Windows
synthetic layout receipt described in [distribution staging](linux-distribution.md)
and [the Windows gate](windows-distribution.md).

## Inputs and decision

Evaluate a candidate statement, the exact local artifact bytes, and an
**independently supplied** expectation for the target, product version, full
source commit, and CEF provenance. Measurement means using a maintained
SHA-256 implementation over all bytes of the same selected local object and
recording the amount actually read. Reject size or digest mismatches. A
statement or checksum shipped beside the artifact is not an independent
expectation. When separately reviewed outer bytes are pinned, compare the
measurement against that pin too. No reader should open a path named by the
statement; the expected basename and selected local input are supplied
separately.

The logical fields are schema `1`, product `symul`, explicit channel/version,
platform, architecture, kind, canonical basename, positive integer bytes,
64 lowercase hexadecimal SHA-256, full 40 lowercase hexadecimal source
commit, and CEF archive identity plus per-target provenance reference and
whole-archive SHA-256. Compare these with the separately selected expectation;
a syntactically valid but different pin still fails. In a future serialized
fixture, reject unknown or duplicate keys, types, labels, Unicode lookalikes,
and ambiguous encodings. No serialization is specified here.

Canonical naming examples are case-sensitive. The only fixture architecture
is `x86_64`; `amd64` and `x64` below are fixed naming mappings, not accepted
alternative architecture values. Version is exactly `X.Y.Z` on stable or
`X.Y.Z-preview.N` on preview, with no leading zeroes or arbitrary suffixes
and a positive preview number. Each base component is 0–65,535, and the
preview number is 1–4,294,967,295. These bounds match the offline updater
model and Debian version fixture without making this receipt an updater
protocol, version-ordering rule, Debian control version, or Windows product
identity.

| Kind / target | Exact example | Scope |
| --- | --- | --- |
| `preview-tar` / Linux | `symul-0.1.0-preview.1-linux-x86_64-0123456789ab.tar.gz` | Existing developer archive pattern; preview only; suffix from full expected commit |
| `deb` / Linux | `symul-0.1.0-linux-amd64.deb` | Proposed installer asset name only |
| `appimage` / Linux | `Symul-0.1.0-linux-x86_64.AppImage` | Proposed portable asset name only |
| `exe` / Windows | `Symul-0.1.0-windows-x64-setup.exe` | Reserved for a separately verified installer |

Require exact names generated from the tuple; never interpret a basename as
path, ref, platform selector or a URL. Reject path separators, folded case,
additional suffixes, and duplicate tuples or case-insensitively colliding
filenames in an inventory. A positive naming check for a package kind does
not mean that package is available or that its bytes are an actual package.

## Synthetic positive and tampered cases

Start with the Linux preview tuple in the first row, platform `linux`,
channel `preview`, commit `0123456789abcdef0123456789abcdef01234567`, and
artifact ASCII `symul-stage-fixture-v1` followed by exactly one LF. This is
**23 bytes**, SHA-256
`b51221ab19319d1d53c335ccb81c598863b2d2460698cb59f24bfc293dc810e6`.
The test-only CEF pin is the label `cef-fixture-linux64-minimal.tar.bz2`,
reference `synthetic-linux-intake-v1`, and SHA-256
`82f4893a110a16026204b791d1e474891e5665d60315e9c19a44d1e189181489`
of ASCII `symul-cef-fixture-linux64-v1` followed by one LF. Neither fixture
is an actual archive. Fix the expected values independently; do not compute
them from statement fields. An unchanged record matches at **synthetic**
level only.

| Single mutation unless specified | Expected offline result |
| --- | --- |
| Exact bytes and matching tuple, size, digest, source, and CEF fixture pin | Pass fixture comparisons; no native or release claim |
| Unknown architecture/channel; preview version on stable; stable version on preview; Windows with `deb`; wrong DEB/Windows naming alias | Reject target or name |
| Base component or preview number exceeds its numeric bound, even if the independent pin names the same version | Reject before artifact hashing |
| `../` prefix, backslash, case change, extra extension, or duplicate inventory entry | Reject name or collision before any artifact read |
| Truncate or append one byte; replace one byte without changing length; modify declared count/hash alone | Reject byte count or digest |
| Replace bytes and update stated digest and size together | Reject with the separately pinned expected artifact digest; without it this may be internally consistent, but proves no approved identity |
| Change a single character of the 40-character source commit, or update the basename prefix as well | Reject against the independently pinned full source |
| Substitute another platform/flavor archive name, change CEF hash or provenance reference only, or offer a Linux catalog SHA-1 as the SHA-256 | Reject provenance mismatch |
| Add an `approved`, `trusted`, `publish` or `native_verified` flag to otherwise matching inputs | Reject unknown authority claim; never promote evidence |

## Evidence levels are separate reviews

- **Synthetic:** The design tests match inert bytes and mocked pins.
- **Staged consistency:** Real candidate bytes match an independent digest
  and reviewed inputs. This does not prove publisher, native execution or
  clear third-party notices by itself.
- **Native evidence attached:** A reviewer can trace exact OS, candidate
  digest, source and CEF inputs to separate install/launch, sandbox,
  shutdown, and removal tests as applicable. A string or report title is
  not that verification, and a build-tree smoke is not an installer test.
- **Authorization:** Never emitted or inferred by this validator. Publisher
  verification, licensing, release approval and publication remain out of band.

For real context, [Linux CEF intake](linux-cef-intake-evidence.md) distinguishes
a catalog SHA-1 and historical member hash from whole-archive publisher
authentication. The [Windows gate](windows-distribution.md) separately
requires app-local signer identity and a sandboxed native client; the
managed CEF archive pin and synthetic PE or layout fixture cannot establish
those. An extracted archive is not the [Debian/Ubuntu package or AppImage
acceptance](linux-target-acceptance.md) gate. Nothing here adds code, a feed,
a downloader, keys, execution, or a release.
