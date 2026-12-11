#!/usr/bin/env bash
# Prospective corresponding-source / relink kit for Symul's custom launcher runtime.
# Builds unprivileged; never mounts, changes sandbox settings, or publishes.
set -euo pipefail
umask 077
export LC_ALL=C TZ=UTC SOURCE_DATE_EPOCH=0 PATH=/usr/bin:/bin
upstream=https://github.com/AppImage/type2-runtime.git
pin=dd6cebedcbddde9c82f89b011e8e1d40b6e43868
fuse_url=https://github.com/libfuse/libfuse/releases/download/fuse-3.15.0/fuse-3.15.0.tar.xz
fuse_sha=70589cfd5e1cff7ccd6ac91c86c01be340b227285c5e200baa284e401eea2ca0
squash_url=https://github.com/vasi/squashfuse/archive/0.5.2.tar.gz
squash_sha=db0238c5981dabbd80ee09ae15387f390091668ca060a7bc38047912491443d3
writer=$(readlink -f -- "$0")
die() { printf 'AppImage runtime candidate: %s\n' "$*" >&2; exit 1; }
fresh() { [[ "$1" == /* && ! -e "$1" && ! -L "$1" ]] || die 'Use a fresh absolute output path.'; }
hashcheck() { printf '%s  %s\n' "$1" "$2" | sha256sum --strict --check - >&2; }
download() {
  curl --silent --show-error --fail --location --proto '=https' --proto-redir '=https' \
    --max-time 120 --max-filesize 20971520 -o "$3" "$1"
  hashcheck "$2" "$3"
}
supported_build() {
  [[ $EUID != 0 && "$(uname -sm)" == 'Linux x86_64' ]] || die 'Use ordinary Linux x86-64.'
  grep -Fxq 'ID=ubuntu' /etc/os-release
  grep -Fxq 'VERSION_ID="24.04"' /etc/os-release || die 'Use the Ubuntu 24.04 glibc baseline.'
  for tool in gcc make meson ninja patch autoconf automake libtoolize readelf nm strip pkg-config \
              dpkg-query python3 tar xz gzip sha256sum; do
    command -v "$tool" >/dev/null || die "Missing build tool: $tool."
  done
}
validate_elf() {
  python3 -BI - "$1" <<'PY'
from pathlib import Path
import re
import subprocess
import sys
path = Path(sys.argv[1])
raw = path.read_bytes()
assert raw[:6] == bytes.fromhex("7f454c460201") and raw[8:11] == b"AI\x02"
assert int.from_bytes(raw[18:20], "little") == 62
def read(*options):
    return subprocess.check_output(["readelf", *options, str(path)], text=True, timeout=20)
dynamic = read("-dW")
needed = set(re.findall(r"\(NEEDED\).*\[([^\]]+)\]", dynamic))
assert {"libc.so.6", "libz.so.1"} <= needed <= {"libc.so.6", "libz.so.1", "libgcc_s.so.1"}, needed
assert not re.search(r"\((?:RPATH|RUNPATH|AUDIT|DEPAUDIT)\)", dynamic)
assert "/lib64/ld-linux-x86-64.so.2" in read("-lW")
versions = {tuple(map(int, part.split("."))) for part in
            re.findall(r"Name: GLIBC_([0-9]+(?:\.[0-9]+)+)", read("-VW"))}
assert versions and max(versions) <= (2, 39), versions
PY
}
relink() {
  local objects=$1 fuse=$2 output=$3
  fresh "$output"
  [[ -f "$fuse" && ! -L "$fuse" && -f "$objects/runtime.o" ]] ||
    die 'Need the reviewed kit and an interface-compatible static libfuse archive.'
  gcc -pie -Wl,--gc-sections,-z,relro,-z,now,--build-id=none \
    -Wl,-T,"$objects/data_sections.ld" \
    "$objects/runtime.o" -Wl,--start-group "$objects/libsquashfuse_ll.a" \
    "$objects/libsquashfuse.a" "$fuse" -Wl,--end-group -lz -pthread -ldl -lrt -o "$output"
  strip --strip-debug --strip-unneeded "$output"
  printf 'AI\002' | dd of="$output" bs=1 count=3 seek=8 conv=notrunc status=none
  chmod 0755 "$output"
  validate_elf "$output"
  [[ "$(timeout -k 1s 8s "$output" --appimage-offset)" == "$(stat -c %s "$output")" ]] ||
    die 'Runtime self-reported the wrong position for the appended image.'
}
build() {
  local source=$1 output=$2
  supported_build
  fresh "$output"
  (cd "$source" && sha256sum --strict --check source-SHA256SUMS)
  hashcheck "$fuse_sha" "$source/fuse-3.15.0.tar.xz"
  hashcheck "$squash_sha" "$source/squashfuse-0.5.2.tar.gz"
  local w
  w=$(mktemp -d)
  (
  trap 'rm -rf -- "$w"' EXIT
  prefix="$w/prefix"
  map="-ffile-prefix-map=$w=/usr/src/appimage-runtime"
  mkdir -p "$w/upstream" "$w/fuse" "$w/squash" "$prefix"
  tar --no-same-owner -xf "$source/type2-runtime.tar" -C "$w/upstream"
  tar --no-same-owner -xJf "$source/fuse-3.15.0.tar.xz" --strip-components=1 -C "$w/fuse"
  tar --no-same-owner -xzf "$source/squashfuse-0.5.2.tar.gz" --strip-components=1 -C "$w/squash"
  patch -d "$w/fuse" -p1 --fuzz=0 --batch <"$w/upstream/patches/libfuse/mount.c.diff"
  CFLAGS="-O2 -fPIC -fstack-protector-strong $map" meson setup \
    --prefix "$prefix" --libdir lib --default-library static --buildtype=release \
    -Dutils=false -Dexamples=false -Dtests=false -Duseroot=false -Ddisable-libc-symbol-version=true \
    "$w/fuse-build" "$w/fuse"
  meson compile -C "$w/fuse-build" -j 2
  meson install -C "$w/fuse-build" --no-rebuild
  [[ -f "$prefix/lib/libfuse3.a" && ! -e "$prefix/lib/libfuse3.so" ]]
  # Launcher only creates gzip SquashFS. System libraries besides zlib are
  # unnecessary, and must not enter the output through host autodetection.
  [[ "$(grep -c '^SQ_CHECK_DECOMPRESS' "$w/squash/configure.ac")" == 5 ]]
  cp "$w/squash/configure.ac" "$w/configure.ac.upstream"
  sed -i -E '/^SQ_CHECK_DECOMPRESS\(\[(XZ|LZO|LZ4|ZSTD)\]/d' "$w/squash/configure.ac"
  [[ "$(grep -c '^SQ_CHECK_DECOMPRESS' "$w/squash/configure.ac")" == 1 ]]
  grep -q '^SQ_CHECK_DECOMPRESS(\[ZLIB\]' "$w/squash/configure.ac"
  (cd "$w/squash"
   ./autogen.sh
   PKG_CONFIG_PATH="$prefix/lib/pkgconfig" CFLAGS="-O2 -fPIC -fstack-protector-strong $map" \
     ./configure --prefix="$prefix" --libdir="$prefix/lib" --disable-shared --enable-static --disable-demo
   make -j 2
   make install)
  # runtime also consumes squashfuse private headers not installed by its
  # public install-data target; same pinned headers as the upstream recipe.
  install -m 0644 "$w/squash"/*.h "$prefix/include/squashfuse/"
  for lib in "$prefix/lib/libsquashfuse.a" "$prefix/lib/libsquashfuse_ll.a"; do
    [[ -f "$lib" ]]
    nm --defined-only "$lib" >"$w/symbols"
    if grep -Eq '[[:space:]][Tt][[:space:]]fuse_(session_mount|session_new|opt_parse)$' "$w/symbols"; then
      die 'libfuse implementation leaked into a non-libfuse relink input.'
    fi
  done
  mkdir -m 0700 "$output"
  mkdir -m 0700 "$output/relink-inputs" "$output/notices" "$output/patches"
  objects="$output/relink-inputs"
  cp -- "$prefix/lib/libsquashfuse_ll.a" "$prefix/lib/libsquashfuse.a" \
    "$prefix/lib/libfuse3.a" "$objects/"
  cp -- "$w/upstream/src/runtime/data_sections.ld" "$objects/"
  cp -- "$w/upstream/patches/libfuse/mount.c.diff" "$output/patches/libfuse-mount.diff"
  diff -u --label squashfuse/configure.ac --label squashfuse/configure.ac \
    "$w/configure.ac.upstream" "$w/squash/configure.ac" >"$output/patches/squashfuse-gzip-only.diff" ||
      [[ "$?" == 1 ]]
  gcc -std=gnu99 -Os -fPIE -fstack-protector-strong -ffunction-sections -fdata-sections \
    -D_FILE_OFFSET_BITS=64 "$map" \
    "-DGIT_COMMIT=\"https://github.com/AppImage/type2-runtime/commit/$pin\"" \
    -I"$prefix/include" -I"$prefix/include/squashfuse" -I"$prefix/include/fuse3" \
    -c "$w/upstream/src/runtime/runtime.c" -o "$objects/runtime.o"
  relink "$objects" "$objects/libfuse3.a" "$output/runtime-x86_64"
  relink "$objects" "$objects/libfuse3.a" "$w/independent-relinked-runtime"
  cmp -- "$output/runtime-x86_64" "$w/independent-relinked-runtime"
  dpkg-query -W -f='${binary:Package}\t${Version}\n' \
    gcc binutils meson ninja-build autoconf automake libtool pkgconf \
    libc6 libc6-dev zlib1g zlib1g-dev >"$output/toolchain-packages.tsv"
  cp -- "$w/upstream/LICENSE" "$output/notices/AppImage-runtime-MIT"
  cp -- "$w/squash/LICENSE" "$output/notices/squashfuse-BSD"
  cp -- "$w/fuse/LICENSE" "$output/notices/libfuse-LICENSE"
  cp -- "$w/fuse/LGPL2.txt" "$output/notices/libfuse-LGPL-2.1"
  cp -- "$w/fuse/GPL2.txt" "$output/notices/libfuse-GPL-2"
  (cd "$objects" && sha256sum -- * >"$output/relink-SHA256SUMS")
  )
}
if [[ "${1:-}" == --relink && $# == 4 ]]; then
  supported_build
  relink "$2" "$3" "$4"
  exit
fi
if [[ "${1:-}" == --from-source && $# == 3 ]]; then
  build "$2" "$3"
  exit
fi
[[ $# == 1 ]] || die 'Usage: build-reviewable-appimage-runtime.sh /fresh/output.'
supported_build
fresh "$1"
out=$1
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
root="$work/Symul-AppImage-Runtime-Source"
mkdir -p "$root/source"
git init -q "$work/upstream"
git -C "$work/upstream" -c protocol.allow=never -c protocol.https.allow=always \
  -c credential.helper= fetch --no-tags --depth=1 "$upstream" "$pin"
[[ "$(git -C "$work/upstream" rev-parse FETCH_HEAD)" == "$pin" ]]
git -C "$work/upstream" archive --format=tar FETCH_HEAD >"$root/source/type2-runtime.tar"
download "$fuse_url" "$fuse_sha" "$root/source/fuse-3.15.0.tar.xz"
download "$squash_url" "$squash_sha" "$root/source/squashfuse-0.5.2.tar.gz"
(cd "$root/source" && sha256sum -- type2-runtime.tar fuse-3.15.0.tar.xz squashfuse-0.5.2.tar.gz >source-SHA256SUMS)
build "$root/source" "$work/rebuild"
for name in relink-inputs notices patches toolchain-packages.tsv relink-SHA256SUMS; do
  mv -- "$work/rebuild/$name" "$root/$name"
done
cp -- "$writer" "$root/rebuild-runtime.sh"
chmod 0755 "$root/rebuild-runtime.sh"
runtime_sha=$(sha256sum "$work/rebuild/runtime-x86_64" | cut -d' ' -f1)
cat >"$root/README.txt" <<RECIPE
Symul Launcher corresponding-source/relink candidate; no legal clearance implied.
Upstream AppImage runtime: $pin, type2-runtime tagged 20251108.
Bundled libfuse 3.15.0 uses the included upstream AppImage mount.c patch.
Bundled squashfuse 0.5.2 uses the included gzip-only configure patch.
System glibc/zlib are shared and not distributed; no mimalloc is included.

On Ubuntu 24.04 x86-64 with the build tools in toolchain-packages.tsv:
  bash ./rebuild-runtime.sh --from-source "\$PWD/source" "\$PWD/rebuild"

To relink with your interface-compatible, modified libfuse static archive:
  bash ./rebuild-runtime.sh --relink "\$PWD/relink-inputs" /absolute/path/libfuse3.a "\$PWD/runtime-x86_64"

Unpack this source kit alongside the AppImage, then replace only the old runtime prefix:
  old_size=\$(./Symul-Launcher-x86_64.AppImage --appimage-offset)
  { cat ./runtime-x86_64; tail -c +"\$((old_size + 1))" ./Symul-Launcher-x86_64.AppImage; } > ./Symul-Launcher-relinked.AppImage
  chmod u+x ./Symul-Launcher-relinked.AppImage
  ./Symul-Launcher-relinked.AppImage

SHA-256 of the exact candidate runtime prefix: $runtime_sha
All configuration used to build this candidate is captured in the source kit.
Relinking and ordinary FUSE launch do not change system sandbox settings.
RECIPE
printf '%s\n' "AppImage type-2 runtime $pin, MIT; changes listed in source kit." \
  'libfuse 3.15.0 with upstream AppImage patch; linked library LGPL-2.1.' \
  'squashfuse 0.5.2, BSD; gzip-only configure change listed in source kit.' \
  'Exact source, build and user relink inputs: AppImage-Runtime-Source.tar.gz' \
  "SHA-256 of bundled runtime prefix: $runtime_sha" >"$work/AppImage-Runtime-Notices.txt"
for notice in AppImage-runtime-MIT squashfuse-BSD libfuse-LICENSE libfuse-LGPL-2.1 libfuse-GPL-2; do
  printf '\n=== %s ===\n\n' "$notice" >>"$work/AppImage-Runtime-Notices.txt"
  cat "$root/notices/$notice" >>"$work/AppImage-Runtime-Notices.txt"
done
tar -C "$work" --sort=name --mtime=@0 --owner=0 --group=0 --numeric-owner \
  -cf - Symul-AppImage-Runtime-Source | gzip -n >"$work/AppImage-Runtime-Source.tar.gz"
mkdir -m 0700 "$out"
install -m 0755 "$work/rebuild/runtime-x86_64" "$out/runtime-x86_64"
install -m 0644 "$work/AppImage-Runtime-Source.tar.gz" "$work/AppImage-Runtime-Notices.txt" "$out/"
python3 -BI - "$out" "$pin" "$runtime_sha" <<'PY'
import hashlib, json, sys
from pathlib import Path
out, pin, runtime = Path(sys.argv[1]), sys.argv[2], sys.argv[3]
def sha(name):
    with (out / name).open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()
assert sha("runtime-x86_64") == runtime
data = dict(schema=1, upstream_commit=pin, runtime_sha256=runtime,
            runtime_size=(out / "runtime-x86_64").stat().st_size,
            runtime_source_sha256=sha("AppImage-Runtime-Source.tar.gz"),
            runtime_notices_sha256=sha("AppImage-Runtime-Notices.txt"),
            same_inputs_relink_byte_identical=True, native_fuse_launch=False)
with (out / "runtime-rebuild.json").open("x", encoding="ascii") as stream:
    json.dump(data, stream, sort_keys=True)
    stream.write("\n")
PY
