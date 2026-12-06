# Distribution candidate evidence worksheet

This worksheet helps reviewers check whether separate observations refer to
the same exact artifact. It does not verify any artifact, create a receipt,
record approval, or sign, deploy, or publish anything. No product evidence
is filled in here. The worked examples are entirely synthetic.

## Identity to carry between steps

- **Provenance key:** platform, architecture, artifact kind, channel, exact
  version, full 40-character source commit, and SHA-256 of the exact CEF
  source archive. These are distinct fields, even when they repeat.
- **Outer candidate key:** provenance key, case-sensitive basename, exact
  byte count, and SHA-256 of the whole final artifact. Use the full values,
  not a hash prefix, basename alone, or a mutable ref. Independently
  selected expected facts are not supplied by the artifact or its package
  listing.
- **Supporting references:** exact enclosed application or component hashes,
  notice inventory, native evidence ID, and observed target OS and version.
  These help interpret an observation but do not replace either key. A
  stable filename or identical application payload does not make a repacked
  or re-signed outer file the same object.

## Blank worksheet for future observations

| Step | Provenance key | Outer candidate key | What was independently established? |
| --- | --- | --- | --- |
| Independently selected expected candidate | Unknown | Unknown | Reference and selection basis: unknown |
| Exact bytes received and staged locally | Unknown | Unknown | Byte count and SHA-256 of selected object: unknown |
| Exact bytes observed in native validation | Unknown | Unknown | OS/version, method, immutable evidence ID and component/notice references: unknown |
| Exact final bytes selected for any future upload | Unknown | Unknown | Repeated byte count and SHA-256 of that object: unknown |

Record differences rather than reconciling them by name. An observation
without the full identity remains unassociated. If outer bytes change after
an earlier observation, preserve the older record under its own key and do
not transfer that observation to the new object.

Runtime and installed support observations are not interchangeable.
An extracted Linux preview launched against its pinned CEF can provide
portable runtime evidence; it does not exercise package ownership,
dependencies, the installed launcher, or removal. A Windows PE or layout
check is not an installed sandboxed launch. An observation on one Ubuntu,
Debian, or Windows version also does not qualify another OS or version.

## Worked examples: synthetic identities only

The following key deliberately uses the synthetic namespace. The hashes are
literal fixture identifiers, not measurements or signatures.

- **Synthetic provenance L:** Linux, x86_64, DEB, preview,
  `0.0.1-preview.1`, source
  `1111111111111111111111111111111111111111`, CEF archive SHA-256
  `2222222222222222222222222222222222222222222222222222222222222222`.
- **Synthetic candidate A:** L, `synthetic-only_0.0.1-preview.1_amd64.deb`,
  23 bytes, outer SHA-256
  `aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa`.
- **Synthetic candidate B:** same provenance, name and count as A, but
  outer SHA-256
  `bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb`.
- **Synthetic candidate C:** same source and CEF facts as L, but portable
  tar kind, `synthetic-only_0.0.1-preview.1_x86_64.tar.gz`, 27 bytes,
  outer SHA-256
  `cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc`.

| Synthetic pairing | Identity result |
| --- | --- |
| Expected A, staged A, observation `synthetic-native-A` says A | The identities agree. This does not establish that native validation succeeded or that A is safe. |
| Expected and staged A, final selected bytes B | Different candidate, although the basename, size, source and CEF match. Do not associate A's observation with B. |
| Extracted portable observation `synthetic-native-C` says C, proposed install candidate A shares its enclosed application hash | Different kind and outer candidate. C's runtime observation cannot stand in for installed validation of A. |
| Native observation says A, later repacking or re-signing changes the outer identity to B | Preserve the original A observation; the same report does not describe the new outer bytes. |

For applicable product evidence requirements, see the
[Linux target acceptance plan](linux-target-acceptance.md), the
[Windows distribution gate](windows-distribution.md), and the
[synthetic receipt fixture](release-candidate-receipt-fixture.md).
