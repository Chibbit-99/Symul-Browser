#!/usr/bin/env bash
# Standalone, no-CEF checks shared by the explicit Linux and Windows workflows.
set -euo pipefail
root="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd -P)"
cd -- "$root"

check_crate() (
  crate=$1
  toolchain=$2
  lock_policy=$3
  cd -- "crates/$crate"
  case "$lock_policy" in
    generated)
      cargo "+$toolchain" generate-lockfile --offline
      ;;
    tracked)
      git ls-files --error-unmatch -- Cargo.lock >/dev/null
      ;;
    history)
      export CARGO_HOME="${RUNNER_TEMP:?}/symul-history-journal-cargo"
      git ls-files --error-unmatch -- Cargo.lock >/dev/null
      rm -- Cargo.lock
      cargo "+$toolchain" generate-lockfile --offline
      git cat-file blob HEAD:crates/symul-history-journal/Cargo.lock | cmp - Cargo.lock
      ;;
    bookmark)
      export CARGO_HOME="${RUNNER_TEMP:?}/symul-bookmark-cargo"
      git ls-files --error-unmatch -- Cargo.lock >/dev/null
      cargo "+$toolchain" fetch --locked
      ;;
    *) return 1 ;;
  esac
  cargo "+$toolchain" fmt --all -- --check
  cargo "+$toolchain" clippy --locked --offline --all-targets -- -D warnings
  cargo "+$toolchain" test --locked --offline
)

failed=0
for spec in 'symul-bookmark-store 1.88.0 bookmark' 'symul-history-journal 1.88.0 history' \
  'symul-offline-bundle 1.100.1 generated' 'symul-update-policy stable tracked' \
  'symul-chrome stable generated' 'symul-content-primitives stable generated' \
  'symul-layout stable generated' 'symul-library-model stable generated' \
  'symul-local-query stable generated' 'symul-portable stable generated'; do
  read -r crate toolchain policy <<< "$spec"
  printf '\n::group::%s (Rust %s)\n' "$crate" "$toolchain"
  # Run checks in a separate Bash process so errexit cannot be suppressed by
  # the outer condition, while reporting every crate instead of the first.
  if ! bash -euo pipefail -c "$(declare -f check_crate); check_crate \"\$@\"" -- "$crate" "$toolchain" "$policy"; then
    printf '::error::%s standalone checks failed\n' "$crate"
    failed=1
  fi
  printf '::endgroup::\n'
done
exit "$failed"
