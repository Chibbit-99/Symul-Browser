#!/usr/bin/env bash
# Build and positively verify the official launcher-only universal AppImage.
set -euo pipefail
[[ ( $# == 3 || $# == 4 ) && "$1" =~ ^[a-f0-9]{40}$ &&
   "$2" =~ ^(0|[1-9][0-9]{0,8})\.(0|[1-9][0-9]{0,8})\.(0|[1-9][0-9]{0,8})$ &&
   "$3" == /* ]] || { echo 'Usage: build-linux-universal-launcher.sh COMMIT VERSION /fresh/output [/absolute/runtime-kit]' >&2; exit 2; }
commit=$1 version=$2 output=$3
kit=${4:-}
[[ -z "$kit" || "$kit" == /* ]] || exit 2
here=$(CDPATH='' cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
repo=$(dirname -- "$here")
[[ $EUID != 0 && "$(uname -sm)" == 'Linux x86_64' &&
   "$(git -C "$repo" rev-parse HEAD)" == "$commit" ]] ||
  { echo 'Build as the ordinary user at this exact x86-64 Linux checkout.' >&2; exit 1; }
[[ ! -e "$output" && ! -L "$output" ]] || { echo 'Use a fresh launcher output path.' >&2; exit 1; }
command -v mksquashfs >/dev/null
command -v unsquashfs >/dev/null
umask 077
scratch=$(mktemp -d)
trap 'rm -rf -- "$scratch"' EXIT
DIR="$scratch/SymulLauncher.AppDir"
mkdir -m 0700 -p "$DIR/usr/lib/symul" "$DIR/usr/share/licenses/symul-launcher"
install -m 0644 "$here/symul-first-use.py" "$DIR/usr/lib/symul/symul-first-use.py"
install -m 0644 "$here/symul-universal-launcher.py" "$DIR/usr/lib/symul/symul-universal-launcher.py"
install -m 0644 "$repo/LICENSE" "$DIR/usr/share/licenses/symul-launcher/LICENSE"

cat >"$DIR/AppRun" <<'APP_RUN'
#!/bin/sh
set -eu
PATH=/usr/bin:/bin
export PATH
here=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd)
run="$here/usr/lib/symul/symul-universal-launcher.py"
if [ "$#" -eq 1 ] && [ "$1" = --terminal-session ]; then
    shift
fi
if [ "$#" -gt 0 ] || [ -t 0 ]; then
    exec /usr/bin/python3 -BI "$run" "$@"
fi
# A graphical launch has no stdin. Start a *second* ordinary AppImage
# invocation in the terminal so the current FUSE mount's lifetime is
# not inherited by a desktop terminal daemon; never evaluate a shell string.
image=${APPIMAGE:?An ordinary AppImage invocation is required.}
case "$image" in /*) ;; *) exit 1;; esac
[ -f "$image" ] && [ -x "$image" ] || exit 1
unset APPDIR APPIMAGE APPIMAGE_EXTRACT_AND_RUN NO_CLEANUP
if [ -x /usr/bin/xdg-terminal-exec ]; then
    exec /usr/bin/xdg-terminal-exec "$image" --terminal-session
elif [ -x /usr/bin/konsole ]; then
    exec /usr/bin/konsole --nofork -e "$image" --terminal-session
elif [ -x /usr/bin/gnome-terminal ]; then
    exec /usr/bin/gnome-terminal --wait -- "$image" --terminal-session
elif [ -x /usr/bin/kgx ]; then
    exec /usr/bin/kgx -- "$image" --terminal-session
elif [ -x /usr/bin/xfce4-terminal ]; then
    exec /usr/bin/xfce4-terminal --disable-server -x "$image" --terminal-session
elif [ -x /usr/bin/xterm ]; then
    exec /usr/bin/xterm -e "$image" --terminal-session
fi
if [ -x /usr/bin/zenity ]; then
    /usr/bin/zenity --error --text='No desktop terminal was found for the Symul Launcher.' || :
fi
echo 'No desktop terminal was found. Open this launcher from a terminal.' >&2
exit 1
APP_RUN
chmod 0755 "$DIR/AppRun"
cat >"$DIR/org.symul.Launcher.desktop" <<'DESKTOP'
[Desktop Entry]
Type=Application
Name=Symul Launcher
Exec=AppRun
Icon=org.symul.Launcher
Terminal=false
Categories=Network;WebBrowser;
DESKTOP
cat >"$DIR/org.symul.Launcher.svg" <<'ICON'
<svg xmlns="http://www.w3.org/2000/svg" width="128" height="128" viewBox="0 0 128 128">
<rect x="4" y="4" width="120" height="120" rx="30" fill="#6252bd"/>
<path d="M35 49h58M35 64h46M35 79h58" stroke="white" stroke-width="8" stroke-linecap="round"/>
</svg>
ICON
ln -s org.symul.Launcher.svg "$DIR/.DirIcon"

# Stable official source/release pin; never use the moving continuous build.
runtime_origin=https://github.com/AppImage/type2-runtime
runtime_url="$runtime_origin/releases/download/20251108/runtime-x86_64"
runtime_hash=2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d
license_url=https://raw.githubusercontent.com/AppImage/type2-runtime/20251108/LICENSE
license_hash=aa154fc9070614bbe7921f89db11efd1dba7a1f3a41685958110e2230f9c0ca1
verified_fetch() {
  local url=$1 sha=$2 path=$3
  curl --fail --silent --show-error --location --proto '=https' --proto-redir '=https' \
    --max-time 90 --max-filesize 2097152 -o "$path" "$url"
  printf '%s  %s\n' "$sha" "$path" | sha256sum --strict --check -
}
if [[ -z "$kit" ]]; then
  verified_fetch "$runtime_url" "$runtime_hash" "$scratch/runtime"
else
  python3 -BI - "$kit" "$scratch/runtime" "$DIR/usr/share/licenses/symul-launcher" <<'KIT_PREFIX'
import hashlib
import json
from pathlib import Path
import re
import shutil
import sys
kit, dst, licenses = map(Path, sys.argv[1:])
source, notes = "AppImage-Runtime-Source.tar.gz", "AppImage-Runtime-Notices.txt"
runtime, proof = kit / "runtime-x86_64", kit / "runtime-rebuild.json"
assert proof.is_file() and not proof.is_symlink() and proof.stat().st_size <= 16384
m = json.loads(proof.read_bytes())
assert set(m) == {"schema", "upstream_commit", "runtime_sha256", "runtime_size",
                  "runtime_source_sha256", "runtime_notices_sha256",
                  "same_inputs_relink_byte_identical", "native_fuse_launch"}
assert type(m["schema"]) is int and m["schema"] == 1
assert m["upstream_commit"] == "dd6cebedcbddde9c82f89b011e8e1d40b6e43868"
assert m["same_inputs_relink_byte_identical"] is True and m["native_fuse_launch"] is False
assert type(m["runtime_size"]) is int and 0 < m["runtime_size"] < 8 * 1024**2
def check(path, wanted, cap):
    assert path.is_file() and not path.is_symlink() and 0 < path.stat().st_size <= cap
    assert re.fullmatch("[a-f0-9]{64}", wanted)
    with path.open("rb") as f:
        assert hashlib.file_digest(f, "sha256").hexdigest() == wanted
assert runtime.stat().st_size == m["runtime_size"]
check(runtime, m["runtime_sha256"], 8 * 1024**2)
check(kit / source, m["runtime_source_sha256"], 32 * 1024**2)
check(kit / notes, m["runtime_notices_sha256"], 4 * 1024**2)
shutil.copyfile(runtime, dst)
shutil.copyfile(kit / notes, licenses / notes)
check(dst, m["runtime_sha256"], 8 * 1024**2)
check(licenses / notes, m["runtime_notices_sha256"], 4 * 1024**2)
KIT_PREFIX
  runtime_hash=$(sha256sum "$scratch/runtime" | cut -d' ' -f1)
  runtime_url='Reviewable rebuilt runtime (source + relink kit, not upstream binary)'
fi
verified_fetch "$license_url" "$license_hash" "$DIR/usr/share/licenses/symul-launcher/AppImage-runtime-MIT"
printf '%s\n' "Bundled AppImage type-2 runtime 20251108 (AppImage upstream)." \
  "Source: $runtime_origin/tree/20251108" "Release: $runtime_url" \
  "Runtime SHA-256: $runtime_hash" \
  "Upstream dependency build recipe: $runtime_origin/blob/20251108/scripts/common/install-dependencies.sh" \
  "Separately linked upstream dependencies: libfuse 3.15.0 (patched), squashfuse 0.5.2, zstd, zlib, mimalloc, musl." \
  > "$DIR/usr/share/licenses/symul-launcher/AppImage-runtime-SOURCE"
# The AppDir becomes read-only and root-owned after mounting. Use public
# read/traverse bits inside that image; the build staging root stays private.
find "$DIR" -type d -exec chmod 0755 {} +
find "$DIR" -type f ! -name AppRun -exec chmod 0644 {} +
python3 -BI - "$scratch/runtime" <<'CHECK_ELF'
from pathlib import Path
import sys
data = Path(sys.argv[1]).read_bytes()
assert data[:6] == b'\x7fELF\x02\x01' and data[8:11] == b'AI\x02'
assert int.from_bytes(data[18:20], "little") == 62
CHECK_ELF
# Stock SquashFS begins immediately after the exact official ELF, as the
# upstream tool writes the same image at offset=ELF-file-size.
payload="$scratch/payload.sqfs"
mksquashfs "$DIR" "$payload" -noappend -no-progress -no-xattrs -all-root \
  -comp gzip -processors 1 -mkfs-time 0 -all-time 0
payload_list="$scratch/payload-files"
unsquashfs -ls "$payload" > "$payload_list"
python3 -BI - "$payload_list" "$kit" <<'VERIFY_PAYLOAD'
from pathlib import Path
import sys
p = set(line.removeprefix("squashfs-root/") for line in Path(sys.argv[1]).read_text().splitlines()
        if line.startswith("squashfs-root/"))
expected = {".DirIcon", "AppRun", "org.symul.Launcher.desktop", "org.symul.Launcher.svg",
             "usr", "usr/lib", "usr/lib/symul", "usr/lib/symul/symul-first-use.py",
             "usr/lib/symul/symul-universal-launcher.py", "usr/share", "usr/share/licenses",
             "usr/share/licenses/symul-launcher", "usr/share/licenses/symul-launcher/LICENSE",
             "usr/share/licenses/symul-launcher/AppImage-runtime-MIT",
             "usr/share/licenses/symul-launcher/AppImage-runtime-SOURCE"}
if sys.argv[2]:
    expected.add("usr/share/licenses/symul-launcher/AppImage-Runtime-Notices.txt")
assert p == expected, p
VERIFY_PAYLOAD
filename=Symul-Launcher-x86_64.AppImage
image="$scratch/$filename"
cat "$scratch/runtime" "$payload" > "$image"
chmod 0755 "$image"
size=$(stat -c %s "$image")
[[ $size -le 20971520 ]]
sha=$(sha256sum "$image" | cut -d' ' -f1)
runtime_size=$(stat -c %s "$scratch/runtime")
[[ "$(timeout -k 2s 10s "$image" --appimage-offset)" == "$runtime_size" ]]
[[ -c /dev/fuse && -r /dev/fuse && -w /dev/fuse ]] ||
  { echo 'No ordinary stock FUSE device access; no launcher release artifact was produced.' >&2; exit 1; }
# The app independently checks that exact APPDIR is a FUSE mount in procfs.
# No extraction or permission/kernel change may turn this proof green.
[[ "$(env -u APPDIR -u APPIMAGE -u APPIMAGE_EXTRACT_AND_RUN -u NO_CLEANUP \
  timeout -k 3s 18s "$image" --launcher-fuse-proof)" == SYMUL_LAUNCHER_NATIVE_FUSE_OK ]]
# Also drive the actual first-use prompt through the public default entrypoint.
python3 -BI "$here/test-linux-universal-launcher.py" --cancel-appimage "$image"
printf '%s  %s\n' "$sha" "$image" | sha256sum --strict --check -
mkdir -m 0700 -- "$output"
install -m 0755 "$image" "$output/$filename"
python3 -BI - "$output" "$commit" "$version" "$filename" "$sha" "$size" <<'WRITE_RECEIPT'
from hashlib import file_digest
import json
from pathlib import Path
import sys
out, commit, version, filename, sha, size = sys.argv[1:]
out = Path(out)
with (out / filename).open("rb") as image:
    assert (out / filename).stat().st_size == int(size)
    assert file_digest(image, "sha256").hexdigest() == sha
receipt = {"schema": 1, "commit": commit, "version": version, "filename": filename,
           "architecture": "x86_64", "sha256": sha, "size": int(size),
           "launcher_only": True, "native_fuse_launch": True}
with (out / "launcher-appimage.json").open("x", encoding="ascii") as stream:
    json.dump(receipt, stream, sort_keys=True)
    stream.write("\n")
WRITE_RECEIPT
