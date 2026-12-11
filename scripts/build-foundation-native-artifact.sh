#!/usr/bin/env bash
# Keep exact Cargo-produced browser and native fixture executables, not target/deps or CEF.
set -euo pipefail
[[ "$#" == 1 && "$(git rev-parse HEAD)" == "$GITHUB_SHA" ]]
payload="$1"
mkdir -m 700 -- "$payload"
mapfile -t libraries < <(find "$CEF_PATH" -type f -name libcef.so -print)
if [[ "${#libraries[@]}" != 1 ]]; then
  printf 'Expected one CEF runtime, found %s.\n' "${#libraries[@]}" >&2
  exit 1
fi
runtime="$(dirname "${libraries[0]}")"
test -r "$runtime/resources.pak"
test -d "$runtime/locales"
export SYMUL_CEF_RESOURCES="$runtime"
export LD_LIBRARY_PATH="$runtime${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
readelf -d target/debug/symul | grep -E "NEEDED|RPATH|RUNPATH"
ldd target/debug/symul | grep -E "lib(c\.so|cef\.so)"

targets=(
  linux-history-fixture
  linux-split-geometry-fixture
  linux-offline-save-fixture
  linux-private-context-fixture
  linux-context-cancel-fixture
  linux-window-lifetime-fixture
  linux-window-fullscreen-fixture
)
args=()
for target in "${targets[@]}"; do args+=(--test "$target"); done
messages="$RUNNER_TEMP/foundation-cargo-messages.jsonl"
cargo +stable test --locked --features desktop --bin symul "${args[@]}" \
  --no-run --message-format=json > "$messages"
native_test=$(python3 - "$messages" "$payload" "${targets[@]}" <<'PY'
import json
import shutil
import sys
from pathlib import Path

messages, destination = map(Path, sys.argv[1:3])
requested = {"symul": ["bin"]} | {name: ["test"] for name in sys.argv[3:]}
found = {}
for line in messages.read_text().splitlines():
    entry = json.loads(line)
    target = entry.get("target", {})
    name = target.get("name")
    if (entry.get("reason") == "compiler-artifact" and entry.get("executable")
            and entry.get("profile", {}).get("test") and name in requested
            and target.get("kind") == requested[name]):
        assert name not in found, name
        found[name] = Path(entry["executable"])
assert set(found) == set(requested), sorted(found)
for name, path in found.items():
    assert path.is_file(), path
    if name == "symul":
        print(path)
    else:
        shutil.copy2(path, destination / name)
PY
)
listed="$(env LD_PRELOAD="${libraries[0]}" "$native_test" --list)"
grep -q 'linux::page_status::tests::' <<< "$listed"
grep -q 'linux::find_bar::tests::' <<< "$listed"
env LD_PRELOAD="${libraries[0]}" "$native_test"

normal_tree="$(cargo +stable tree --locked --edges normal)"
if grep -Fq 'symul-layout' <<< "$normal_tree"; then exit 1; fi
if grep -Fq 'symul-offline-bundle' <<< "$normal_tree"; then exit 1; fi
cargo +stable metadata --no-deps --format-version 1 |
  python3 -c 'import json,sys; rows=[p["version"] for p in json.load(sys.stdin)["packages"] if p["name"]=="symul"]; assert len(rows)==1; print(rows[0])' > "$payload/version"
printf '%s\n' "$GITHUB_SHA" > "$payload/commit"
cp -p -- target/debug/symul "$payload/symul"
