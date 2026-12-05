# Pinned Linux CEF provenance and license intake

Read-only evidence for the Linux x86-64 CEF used by the Symul preview. This
is not a downloaded runtime, an approved receipt, an authenticity assertion
or permission to distribute.

## Exact published candidate

- The CEF project links its [Automated Builds CDN](https://cef-builds.spotifycdn.com/index.html).
  The candidate is `cef_binary_158.0.6+g23f1736+chromium-158.0.8127.89_linux64_minimal.tar.bz2`
  on the exact HTTPS origin `https://cef-builds.spotifycdn.com`. CEF revision
  `23f1736e2d5e65155607a588e09ab3efd254dd38` pins
  [Chromium 158.0.8127.89](https://github.com/chromiumembedded/cef/blob/23f1736e2d5e65155607a588e09ab3efd254dd38/CHROMIUM_BUILD_COMPATIBILITY.txt).
- Catalog SHA-1: `ec558d6b418d5e31c8ee630f53c3983128d1cbe0`.
  The independent [cef-rs upstream job](https://github.com/tauri-apps/cef-rs/actions/runs/45964142721/job/140388680820)
  at `32107920c9e9a4ffcd30a8a9bd7243f40d875122` downloaded this exact archive,
  checked its catalog SHA-1 and extracted it. This is corroboration of the
  old catalog value, not a signed attestation from the CEF publisher.
  The [downloader selects the minimal file and checks SHA-1](https://github.com/tauri-apps/cef-rs/blob/32107920c9e9a4ffcd30a8a9bd7243f40d875122/download-cef/src/lib.rs#L260-L335);
  its [archive record](https://github.com/tauri-apps/cef-rs/blob/32107920c9e9a4ffcd30a8a9bd7243f40d875122/download-cef/src/lib.rs#L401-L416)
  stores type, name and SHA-1, not the digest of the current extracted files.
- Symul's [HTTPS HEAD-only diagnostic](https://github.com/Chibbit-99/Symul-Browser/actions/runs/47384577525/job/145221398081)
  recorded **339,902,305 compressed bytes**. A historical
  [extracted-ELF diagnostic](https://github.com/Chibbit-99/Symul-Browser/actions/runs/47322598158/job/145005598490)
  recorded `libcef.so` SHA-256
  `734487a56fba9e85ab80a83c31afb69b97edece7fe68fbb528a7fe78dc342b16`.
  Neither checks all of the archive or authenticates its publisher.
  Cargo.lock digests identify crates, not the separately fetched CEF binary.
- **Not verified:** a vendor-published SHA-256 or a rooted signature/attestation
  for this exact Linux archive. The published tooling exposes the catalog
  SHA-1 check; prospective `.sha256`, `.asc` and `.sig` URLs were not
  verifiable in this audit. This is not a claim that those URLs returned
  404. The [CEF source commit](https://github.com/chromiumembedded/cef/commit/23f1736e2d5e65155607a588e09ab3efd254dd38)
  is marked unsigned by the Git API; even a signed source commit would not
  be a signature over this binary. Do not substitute Windows signed runtime
  evidence or a hash of a different Linux flavor.

## Separate license witness

The exact upstream [CEF root LICENSE.txt](https://github.com/chromiumembedded/cef/blob/23f1736e2d5e65155607a588e09ab3efd254dd38/LICENSE.txt)
is a three-clause BSD-style text, **1,662 bytes**, Git blob
`b55d613db340595b60f2736c55abfae5c105bb11`, SHA-256
`058c3827ffb827ff3edda471ae7e1bb1d1aa5931985f0126043ccd33409e792f`.
The pinned [packaging generator](https://github.com/chromiumembedded/cef/blob/23f1736e2d5e65155607a588e09ab3efd254dd38/tools/make_distrib.py#L902-L934)
copies that file to the archive root using [its byte-copy helper](https://github.com/chromiumembedded/cef/blob/23f1736e2d5e65155607a588e09ab3efd254dd38/tools/file_util.py#L81-L94)
and obtains `CREDITS.html` separately from the compiled Chromium credits
output. That pins the expected root license, not the unseen tar member or
the bundled Chromium notices. The
[cef-rs installed layout](https://github.com/tauri-apps/cef-rs/blob/32107920c9e9a4ffcd30a8a9bd7243f40d875122/download-cef/src/lib.rs#L525-L568)
retains `CREDITS.html` but removes the remaining archive root, including
`LICENSE.txt`. In any approved intake, preserve and compare the actual root
license and retain byte-exact credits from the same archive before flattening.
Review applicable bundled third-party notices and the locked Rust dependency
notices separately; a file named LICENSE alone does not clear release.

## Recommended decision gate

1. Prefer official maintainer-supplied signed evidence for this exact archive:
   verify the publisher or trusted builder identity, signature, and exact
   archive SHA-256 subject against a separately trusted key or identity.
   The [SLSA verification guidance](https://slsa.dev/spec/v1.2/verifying-artifacts)
   describes why both subject digest and provenance trust matter.
2. If no such evidence is available, keep distribution held unless the owner
   explicitly accepts a controlled intake from the exact official HTTPS
   origin as the trust decision. Do not let CI silently bless a new payload.
   An approved isolated intake can verify the independently recorded name,
   advertised size and SHA-1 against the actual archive, retain the original
   bytes, calculate a SHA-256, record the source/metadata/reviewer, and obtain
   a reviewed per-file manifest and license receipt before processing binaries.
   Keep origin verification separate from later checksums and attestations.
   Generating SHA-256 locally is strong byte pinning **after that intake**;
   it is not independent proof of origin or a vendor signature.
   See [NIST's SHA-1 transition guidance](https://www.nist.gov/news-events/news/2022/12/nist-transitioning-away-sha-1-all-applications).
3. Before any downloadable test build, ensure later staging reads only the
   already reviewed SHA-256-pinned payload, check repeatable manifest/hash
   results and real sandboxed Ubuntu and Debian target acceptance, and make
   a separate distribution decision. A Symul output signature would identify
   the Symul publisher, not retroactively authenticate the vendor input.

No candidate archive, ELF, credits, or runtime was downloaded or executed
in this audit. No receipt, sandbox change, release, or publication was made.
