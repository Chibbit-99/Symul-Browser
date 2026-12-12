#!/bin/bash
# Qualify the final AppImage bytes in independent disposable Debian/Ubuntu Server guests.
set -euo pipefail
umask 077
fail() { printf '%s\n' "$*" >&2; exit 1; }

[[ $# == 3 || $# == 4 ]] || fail "usage: $0 /absolute/Symul-Launcher-x86_64.AppImage SHA256 /absolute/fresh-receipts [all|debian-13|ubuntu-24.04|ubuntu-26.04]"
filename=Symul-Launcher-x86_64.AppImage
[[ $1 == /* && $1 != *$'\n'* && $3 == /* && $3 != *$'\n'* && -f $1 && ! -L $1 &&
   ${1##*/} == "$filename" && $2 =~ ^[0-9a-f]{64}$ && ! -e $3 && ! -L $3 &&
   $EUID != 0 && $(uname -m) == x86_64 ]] || fail "Require one exact AppImage, its digest and a fresh output under an ordinary x86-64 Linux controller."
candidate=$(realpath -e -- "$1") sha=$2 out=$3
selector=${4:-all}
case "$selector" in
  all) targets=(debian-13 ubuntu-24.04 ubuntu-26.04) ;;
  debian-13|ubuntu-24.04|ubuntu-26.04) targets=("$selector") ;;
  *) fail "Unknown guest selector: $selector" ;;
esac
size=$(stat -c '%s' -- "$candidate")
[[ "$size" =~ ^[1-9][0-9]*$ && $size -le 33554432 ]] || fail "Unexpected launcher-only AppImage size."
verify() { [[ $(sha256sum < "$candidate") == "$sha  -" ]] || fail "The local candidate SHA-256 changed."; }
verify
here=$(dirname -- "$(realpath -e -- "${BASH_SOURCE[0]}")")
fixture=$here/test-native-launcher-appimage.py
[[ -f $fixture && ! -L $fixture ]] || fail "Missing ordinary-user fixture."
for tool in curl genisoimage python3 qemu-img qemu-system-x86_64 ssh ssh-keygen scp stat timeout; do
  command -v "$tool" >/dev/null || fail "Missing controller prerequisite: $tool"
done

scratch=$(mktemp -d "${TMPDIR:-/tmp}/symul-launcher-guests.XXXXXXXX")
vm= qemu= phase= target=
cleanup() {
  local code=$?
  if (( code != 0 )) && [[ -n $vm ]]; then
    printf 'Launcher AppImage qualification failed on %s during %s (exit %s).\n' "$target" "$phase" "$code" >&2
    tail -n 30 "$vm"/{serial,qemu,connect,apt}.log 2>/dev/null || :
  fi
  if [[ -n $qemu ]]; then kill "$qemu" 2>/dev/null || :; wait "$qemu" 2>/dev/null || :; fi
  rm -rf -- "$scratch"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
mkdir "$scratch/receipts"
download=(curl --fail --silent --show-error --location --proto '=https' --proto-redir '=https'
          --retry 2 --retry-max-time 420 --connect-timeout 12 --max-time 300)
signer=D2EB44626FDDC30B513D5BB71A5D6C4C7DB87C81
keyring=/usr/share/keyrings/ubuntu-cloudimage-keyring.gpg
accel=(-accel tcg -cpu max)
if [[ -r /dev/kvm && -w /dev/kvm ]]; then accel=(-accel kvm -cpu host); fi

for target in "${targets[@]}"; do
  verify
  vm=$(mktemp -d "$scratch/guest.XXXXXXXX")
  phase="verify pinned official guest image"
  admin_user=ubuntu
  image_sha512= image_sha256= image_signer=
  case "$target" in
    debian-13)
      admin_user=debian
      image_url=https://cloud.debian.org/images/cloud/trixie/20261209-2687/debian-13-generic-amd64-20261209-2687.qcow2
      image_sha512=57c43b80ddfa1d097bbc97d4cade1b13e6804bbd292e529354a5abe492e43a4f9b215f38ec6229cd517621caa2970fba7905a3df5b7869de26faa42e5ad77795
      ;;
    ubuntu-24.04|ubuntu-26.04)
      if [[ "$target" == ubuntu-24.04 ]]; then
        release=noble/release-20261017
        image_sha256=04e8f2461a16a44e78a370284471f29616cdd9baf1893df25807b71f985b6c94
      else
        release=resolute/release-20261129
        image_sha256=28e6cfe70a195c262710462f8047639f7948b48adcb4a3f1417fe1a53850ab6d
      fi
      command -v gpgv >/dev/null && [[ -r $keyring ]] ||
        fail "Missing controller Ubuntu cloud image trust keyring or gpgv."
      image_name="ubuntu-${target#ubuntu-}-server-cloudimg-amd64.img"
      base=https://cloud-images.ubuntu.com/releases/$release
      image_url="$base/$image_name"
      "${download[@]}" --max-filesize 4194304 "$base/SHA256SUMS" -o "$vm/SHA256SUMS"
      "${download[@]}" --max-filesize 1048576 "$base/SHA256SUMS.gpg" -o "$vm/SHA256SUMS.gpg"
      mkdir "$vm/gpgv"
      gpgv --homedir "$vm/gpgv" --keyring "$keyring" --status-fd 1 \
        "$vm/SHA256SUMS.gpg" "$vm/SHA256SUMS" > "$vm/signature.status"
      awk -v signer="$signer" '
        $1 == "[GNUPG:]" && $2 == "VALIDSIG" && ($3 == signer || $12 == signer) { ++valid }
        END { exit valid != 1 }
      ' "$vm/signature.status" || fail "Wrong Ubuntu manifest signer."
      awk -v name="*$image_name" -v sha="$image_sha256" '
        $2 == name { ++found; if ($1 == sha) ++match_count }
        END { exit !(found == 1 && match_count == 1) }
      ' "$vm/SHA256SUMS" || fail "Signed Ubuntu cloud image digest disagrees with the pin."
      image_signer=$signer
      ;;
  esac
  "${download[@]}" --max-filesize 2147483648 "$image_url" -o "$vm/base.qcow2"
  if [[ -n $image_sha512 ]]; then
    printf '%s  %s\n' "$image_sha512" "$vm/base.qcow2" | sha512sum --strict --check
  else
    printf '%s  %s\n' "$image_sha256" "$vm/base.qcow2" | sha256sum --strict --check
  fi

  phase="boot guest with distinct disposable ordinary and provisioning users"
  qemu-img create -q -f qcow2 -F qcow2 -b "$vm/base.qcow2" "$vm/guest.qcow2" 10G
  ssh-keygen -q -t ed25519 -N '' -C symul-launcher-disposable -f "$vm/ssh-key"
  key=$(cat "$vm/ssh-key.pub")
  cat > "$vm/meta-data" <<META
instance-id: symul-launcher-$target
local-hostname: symul-launcher-test
META
  cat > "$vm/user-data" <<DATA
#cloud-config
users:
  - default
  - name: symul-test
    shell: /bin/bash
    groups: []
    lock_passwd: true
    ssh_authorized_keys:
      - $key
ssh_authorized_keys:
  - $key
ssh_pwauth: false
DATA
  genisoimage -quiet -output "$vm/seed.iso" -volid CIDATA -joliet -rock \
    "$vm/meta-data" "$vm/user-data"
  port=$(python3 -BI -c 'import socket; s = socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])')
  cat > "$vm/ssh.conf" <<CONFIG
Host disposable
  HostName 127.0.0.1
  Port $port
  IdentityFile "$vm/ssh-key"
  UserKnownHostsFile "$vm/known-hosts"
  GlobalKnownHostsFile /dev/null
  StrictHostKeyChecking accept-new
  IdentitiesOnly yes
  BatchMode yes
  ConnectTimeout 3
  ServerAliveInterval 10
  ServerAliveCountMax 3
CONFIG
  qemu-system-x86_64 "${accel[@]}" -smp 2 -m 4096 -machine pc \
    -display none -serial "file:$vm/serial.log" -monitor none -no-reboot \
    -drive "if=virtio,format=qcow2,file=$vm/guest.qcow2,discard=unmap" \
    -drive "if=virtio,format=raw,file=$vm/seed.iso,readonly=on" \
    -netdev "user,id=net0,hostfwd=tcp:127.0.0.1:$port-:22" \
    -device virtio-net-pci,netdev=net0,romfile= > "$vm/qemu.log" 2>&1 &
  qemu=$!
  user=(ssh -F "$vm/ssh.conf" symul-test@disposable)
  admin=(ssh -F "$vm/ssh.conf" "$admin_user@disposable")
  copy=(scp -qp -F "$vm/ssh.conf")
  deadline=$((SECONDS+240))
  until timeout 7 "${user[@]}" 'test -e /var/lib/cloud/instance/boot-finished' >"$vm/connect.log" 2>&1; do
    kill -0 "$qemu" && (( SECONDS < deadline )) || fail "Pinned guest did not boot within four minutes."
    sleep 2
  done
  timeout 15 "${user[@]}" 'umask 077; mkdir -m 700 "$HOME/witness"'
  timeout 45 "${copy[@]}" "$candidate" "$fixture" symul-test@disposable:witness/
  phase="measure initial protections and documented FUSE prerequisite"
  timeout 25 "${user[@]}" "cd witness; python3 -BI test-native-launcher-appimage.py $target --snapshot > baseline.json; cat baseline.json" > "$vm/baseline.json"
  prereq=stock
  if python3 -BI -c 'import json,sys; sys.exit(json.load(open(sys.argv[1]))["fuse3"] is not None)' "$vm/baseline.json"; then
    if ! timeout 12 "${user[@]}" 'test -x /usr/bin/fusermount3'; then
      phase="provision only the standard FUSE3 application prerequisite from distro APT"
      # The provisioning account never handles or launches the app; the test account has no sudo.
      # On Debian 13 the package's normal dpkg triggers rebuild the initramfs.
      # Leave those triggers enabled and give the disposable guest finite headroom.
      apt_budget=180
      if [[ "$target" == debian-13 ]]; then apt_budget=480; fi
      apt_started=$SECONDS apt_status=0
      printf 'Launcher FUSE3 provisioning on %s (budget %ss).\n' "$target" "$apt_budget"
      timeout "$apt_budget" "${admin[@]}" bash -s >"$vm/apt.log" 2>&1 <<'FUSE3' || apt_status=$?
set -eu
SECONDS=0
printf 'FUSE3 APT update (elapsed %ss).\n' "$SECONDS"
sudo -n apt-get -o Acquire::Retries=1 -o Acquire::http::Timeout=15 update </dev/null
printf 'FUSE3 APT install and dpkg triggers (elapsed %ss).\n' "$SECONDS"
sudo -n env DEBIAN_FRONTEND=noninteractive apt-get -y --no-install-recommends --no-remove -o DPkg::Lock::Timeout=30 install fuse3 </dev/null
printf 'FUSE3 APT ready (elapsed %ss).\n' "$SECONDS"
FUSE3
      grep -E '^FUSE3 APT (update|install and dpkg triggers|ready) \(elapsed [0-9]+s\)\.$' "$vm/apt.log" || :
      printf 'Launcher FUSE3 provisioning on %s exited %s after %ss (budget %ss).\n' \
        "$target" "$apt_status" "$((SECONDS - apt_started))" "$apt_budget"
      if (( apt_status != 0 )); then exit "$apt_status"; fi
      prereq=apt-fuse3
    fi
  fi

  phase="ordinary native FUSE and no-argument PTY launch"
  timeout 70 "${user[@]}" bash -s -- "$target" "$sha" "$size" "$prereq" <<'GUEST' > "$vm/ordinary.json"
set -euo pipefail
cd "$HOME/witness"
python3 -BI test-native-launcher-appimage.py "$1" --image "$PWD/Symul-Launcher-x86_64.AppImage" \
  --sha256 "$2" --size "$3" --prerequisites "$4" --baseline baseline.json
GUEST
  verify
  python3 -BI - "$vm/ordinary.json" "$scratch/receipts/$target.json" "$target" "$sha" "$size" \
    "$image_url" "$image_sha512" "$image_sha256" "$image_signer" "${accel[1]}" "$prereq" <<'PY'
import json
from pathlib import Path
import sys
source, output, target, sha, size, url, img512, img256, signer, accel, prereq = sys.argv[1:]
path = Path(source)
if path.stat().st_size > 16384:
    raise SystemExit("Unexpectedly large ordinary launcher witness.")
data = json.loads(path.read_text(encoding="utf-8"))
if (data["target"], data["sha256"], data["size"], data["prerequisites"]) != (target, sha, int(size), prereq):
    raise SystemExit("Receipt failed exact guest/candidate identity check.")
flags = ("apparmor", "fuse_device_unchanged", "native_fuse_launch", "pty_cancel")
if not all(data[field] is True for field in flags) or data["graphical_no_stdin"] is not False:
    raise SystemExit("Missing ordinary native launcher proof.")
data.update(schema=1, guest_image_url=url, guest_image_sha512=img512 or None,
            guest_image_sha256=img256 or None, guest_image_signer=signer or None, acceleration=accel)
with Path(output).open("x", encoding="utf-8") as handle:
    json.dump(data, handle, sort_keys=True)
    handle.write("\n")
PY
  printf 'Launcher native FUSE and default PTY passed on %s (%s prerequisite).\n' "$target" "$prereq"
  kill "$qemu"; wait "$qemu" || :
  qemu=
  rm -rf -- "$vm"
  vm=
done
verify
mkdir -m 0700 -- "$out"
cp -- "$scratch/receipts/"*.json "$out/"
