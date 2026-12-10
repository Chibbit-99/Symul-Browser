#!/bin/bash
# Build exact Debian 13 x64 candidate bytes as an ordinary build user.
set -euo pipefail
umask 077

[[ "$#" == 5 ]] || { echo "usage: build-debian-candidate.sh COMMIT VERSION CEF_ARCHIVE WORK_DIRECTORY MODE" >&2; exit 2; }
commit=$1
version=$2
cef_archive=$(realpath -- "$3")
work=$(realpath -- "$4")
mode=$5
toolchain=1.100.1
baseline=d7ad0685dc3f55275d23abb78ad4909765c69ecb
target=x86_64-unknown-linux-gnu
[[ "$commit" =~ ^[a-f0-9]{40}$ && "$version" =~ ^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$ ]]
[[ "$mode" == rehearsal || "$mode" == protected ]]
[[ $(id -u) -ne 0 && $(uname -m) == x86_64 ]]
[[ $(git rev-parse HEAD) == "$commit" ]]
[[ -z $(git status --porcelain --untracked-files=normal) ]]
[[ -d "$work" && ! -e "$work/candidate" && ! -e "$work/baseline" ]]
[[ $(rustc "+$toolchain" -V) == 'rustc 1.100.1 (20ddd0171 2026-11-25)' ]]

# An override may point at a locally downloaded archive. The verifier still
# requires the checked-in SHA-256 before extracting a single byte.
bash scripts/stage-pinned-linux-cef.sh "$cef_archive" "$work/cef"
printf '%s  %s\n' \
  058c3827ffb827ff3edda471ae7e1bb1d1aa5931985f0126043ccd33409e792f "$work/cef/LICENSE.txt" \
  dfb7dd8d2377ba0c1eb35690fa60019a6c4b2cf2d732a6ffe64191b3b427d3d0 "$work/cef/CREDITS.html" |
  sha256sum --strict --check
export CEF_PATH="$work/cef" RUSTUP_TOOLCHAIN="$toolchain"
export CARGO_TARGET_DIR="${SYMUL_CANDIDATE_CARGO_TARGET_DIR:-$work/target}"

# Build the launcher only once. Both actual browser builds install the exact
# same launcher bytes, so the upgrade tests do not replace the launcher.
cargo build --locked --release --target "$target" --manifest-path crates/symul-launcher/Cargo.toml --bin symul-launcher
launcher="$CARGO_TARGET_DIR/$target/release/symul-launcher"
candidate="$work/candidate"
mkdir -m 700 "$candidate" "$work/baseline"
python3 -BI scripts/debian-candidate-notices.py --output "$work/RUST-DEPENDENCIES.txt"

stage_browser() {
  local checkout=$1 build=$2 version_label=$3 destination=$4
  SYMUL_BUILD_COMMIT="$build" cargo build --manifest-path "$checkout/Cargo.toml" \
    --locked --release --target "$target" --features desktop --bin symul
  python3 -BI scripts/stage-linux-user.py --debian13 --reviewed-rust-notices "$work/RUST-DEPENDENCIES.txt" \
    --binary "$CARGO_TARGET_DIR/$target/release/symul" --launcher "$launcher" \
    --runtime "$CEF_PATH" --commit "$build" --version "$version_label" --output "$destination/assets"
}
stage_browser "$PWD" "$commit" "$version" "$candidate"
git cat-file -e "$baseline^{commit}" 2>/dev/null || git fetch --no-tags origin "$baseline"
git worktree add --detach "$work/baseline-source" "$baseline"
trap 'git worktree remove "$work/baseline-source"' EXIT
stage_browser "$work/baseline-source" "$baseline" "0.0.0-baseline" "$work/baseline"
python3 -BI scripts/debian-candidate-receipt.py build --work "$work" \
  --commit "$commit" --version "$version" --baseline "$baseline" --mode "$mode" --producer-run "${GITHUB_RUN_ID:-}"
