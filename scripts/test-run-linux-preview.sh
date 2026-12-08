#!/bin/bash -p
# Tests only --check against synthetic files. The browser is never executed.
set -euo pipefail
script_dir="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)"
helper="$script_dir/run-linux-preview.sh"

expect_failure() {
  local expected="$1" output
  shift
  if output="$("$@" 2>&1)"; then
    echo "Expected the preview helper to reject: $expected" >&2
    exit 1
  fi
  if [[ "$output" != *"$expected"* ]]; then
    printf '%s\n' "$output" >&2
    exit 1
  fi
}

if (( UID == 0 )); then
  expect_failure 'non-root user session' "$helper" --check /not-a-browser /not-a-runtime
  echo 'Root refusal passed; use a private non-root home for the remaining synthetic checks.'
  exit 0
fi

umask 077
fixture="$(mktemp -d -- "$HOME/.symul-launch-test.XXXXXX")"
trap 'rm -rf -- "$fixture"' EXIT
runtime="$fixture/runtime"
mkdir -p -- "$runtime/locales" "$fixture/empty-loader"

/usr/bin/python3 -I -S - "$fixture" <<'PY'
import json
from pathlib import Path
import struct
import sys

fixture = Path(sys.argv[1])
runtime = fixture / "runtime"

def header(kind, machine):
    return b"\x7fELF\x02\x01\x01" + b"\x00" * 9 + struct.pack("<HHI", kind, machine, 1)

(fixture / "symul").write_bytes(header(3, 62))
(fixture / "symul").chmod(0o700)
(fixture / "wrong-arch").write_bytes(header(3, 183))
(runtime / "libcef.so").write_bytes(header(3, 62))
for relative in ("resources.pak", "icudtl.dat", "locales/en-US.pak"):
    (runtime / relative).write_bytes(b"synthetic, never loaded\n")
receipt = {
    "name": "cef_binary_158.0.6+g23f1736+chromium-158.0.8127.89_linux64_minimal.tar.bz2",
    "type": "minimal",
    "sha1": "ec558d6b418d5e31c8ee630f53c3983128d1cbe0",
}
(runtime / "archive.json").write_text(json.dumps(receipt), encoding="utf-8")
(fixture / "wrong-receipt").write_text(json.dumps(dict(receipt, sha1="0" * 40)), encoding="utf-8")
(fixture / "wrong-name").write_text(json.dumps(dict(receipt, name="other.tar.bz2")), encoding="utf-8")
PY

"$helper" --check "$fixture/symul" "$runtime" --start-url=https://example.test/ |
  grep -F 'Preflight passed; nothing was launched.'
"$helper" --check "$fixture/symul" "$runtime" --home-url=https://home.test/ |
  grep -F 'Preflight passed; nothing was launched.'
"$helper" --check "$fixture/symul" "$runtime" \
  --home-url=http://127.0.0.1:32100/home --start-url=https://example.test/ |
  grep -F 'Preflight passed; nothing was launched.'
# Only synthetic paths and --check: no disposable profile or CEF process.
mkdir -- "$fixture/profile-scratch"
ln -s -- "$fixture/profile-scratch" "$fixture/profile-scratch-alias"
ln -s -- "$runtime/locales" "$fixture/runtime-scratch-alias"
for scratch in "" /tmp "$fixture/profile-scratch" "$fixture/profile-scratch-alias"; do
  env TMPDIR="$scratch" "$helper" --check "$fixture/symul" "$runtime" |
    grep -F 'Preflight passed; nothing was launched.'
done
env -u TMPDIR "$helper" --check "$fixture/symul" "$runtime" |
  grep -F 'Preflight passed; nothing was launched.'
for scratch in './profile-scratch' "$fixture/missing" "$fixture/symul"; do
  expect_failure 'absolute existing directory for TMPDIR' env TMPDIR="$scratch" \
    "$helper" --check "$fixture/symul" "$runtime"
done
for scratch in "$runtime" "$runtime/locales" "$fixture/runtime-scratch-alias"; do
  expect_failure 'TMPDIR outside the selected CEF runtime' env TMPDIR="$scratch" \
    "$helper" --check "$fixture/symul" "$runtime"
done
expect_failure 'explicit absolute paths' "$helper" --check ./symul "$runtime"
expect_failure 'at most one --start-url' "$helper" --check "$fixture/symul" "$runtime" --no-sandbox
expect_failure 'at most one --start-url' "$helper" --check "$fixture/symul" "$runtime" \
  --home-url=https://home.test/ --home-url=https://other.test/
expect_failure 'at most one --start-url' "$helper" --check "$fixture/symul" "$runtime" \
  --start-url=https://example.test/ --start-url=https://other.test/
expect_failure 'at most one --start-url' "$helper" --check "$fixture/symul" "$runtime" \
  --home-url=file:///tmp/example
expect_failure 'at most one --start-url' "$helper" --check "$fixture/symul" "$runtime" \
  --home-url
expect_failure 'at most one --start-url' "$helper" --check "$fixture/symul" "$runtime" \
  --home-url=https://home.test/ --start-url=https://example.test/ --no-sandbox
if denial="$("$helper" --check "$fixture/symul" "$runtime" \
  --home-url=file:///private-synthetic-argv-marker 2>&1)"; then
  echo 'Expected invalid Home argv to be refused.' >&2
  exit 1
fi
if [[ "$denial" == *private-synthetic-argv-marker* ]]; then
  echo 'The preview helper echoed rejected Home argv.' >&2
  exit 1
fi
expect_failure 'Unset LD_LIBRARY_PATH' env LD_LIBRARY_PATH="$fixture/empty-loader" \
  "$helper" --check "$fixture/symul" "$runtime"
expect_failure 'Unset CHROME_DEVEL_SANDBOX' env CHROME_DEVEL_SANDBOX="$fixture/no-sandbox" \
  "$helper" --check "$fixture/symul" "$runtime"

cp -- "$runtime/libcef.so" "$fixture/good-elf"
cp -- "$fixture/wrong-arch" "$runtime/libcef.so"
expect_failure 'expected kind' "$helper" --check "$fixture/symul" "$runtime"
cp -- "$fixture/good-elf" "$runtime/libcef.so"

cp -- "$runtime/archive.json" "$fixture/good-receipt"
for bad in wrong-name wrong-receipt; do
  cp -- "$fixture/$bad" "$runtime/archive.json"
  expect_failure 'pinned CEF build' "$helper" --check "$fixture/symul" "$runtime"
done
cp -- "$fixture/good-receipt" "$runtime/archive.json"

mv -- "$runtime" "$runtime:other"
expect_failure 'paths without whitespace' "$helper" --check "$fixture/symul" "$runtime:other"
mv -- "$runtime:other" "$runtime"
chmod g+w "$runtime"
expect_failure 'unsafe directory' "$helper" --check "$fixture/symul" "$runtime"
echo 'Synthetic Linux preview preflight checks passed (no browser was executed).'
