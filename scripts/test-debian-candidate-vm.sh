#!/bin/bash
# Boot a separate stock Debian 13 guest; the test account has no sudo rights.
set -euo pipefail
umask 077
[[ "$#" == 2 ]] || { echo "usage: test-debian-candidate-vm.sh WORK_DIRECTORY DEBIAN_QCOW2" >&2; exit 2; }
work=$(realpath -- "$1")
image=$(realpath -- "$2")
candidate="$work/candidate/assets"
baseline="$work/baseline/assets"
vm=$(mktemp -d "$work/vm.XXXXXX")
image_sha=57c43b80ddfa1d097bbc97d4cade1b13e6804bbd292e529354a5abe492e43a4f9b215f38ec6229cd517621caa2970fba7905a3df5b7869de26faa42e5ad77795
printf '%s  %s\n' "$image_sha" "$image" | sha512sum --strict --check
commit=$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))["commit"])' "$candidate/build.json")
previous=$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))["baseline"])' "$candidate/build.json")
port=$(python3 -c 'import socket; s=socket.socket(); s.bind(("127.0.0.1",0)); print(s.getsockname()[1])')
qemu_share="${SYMUL_QEMU_SHARE:-/usr/share/qemu}"
seabios_share="${SYMUL_SEABIOS_SHARE:-/usr/share/seabios}"
qemu-img create -f qcow2 -F qcow2 -b "$image" "$vm/guest.qcow2" 12G
ssh-keygen -q -t ed25519 -N '' -C symul-disposable-guest -f "$vm/ssh-key"
key=$(cat "$vm/ssh-key.pub")
cat > "$vm/meta-data" <<'DATA'
instance-id: symul-debian13-candidate-01
local-hostname: symul-debian13
DATA
cat > "$vm/user-data" <<DATA
#cloud-config
users:
  - default
  - name: symul-test
    shell: /bin/bash
    lock_passwd: true
    ssh_authorized_keys:
      - $key
ssh_authorized_keys:
  - $key
DATA
genisoimage -quiet -output "$vm/seed.iso" -volid CIDATA -joliet -rock "$vm/meta-data" "$vm/user-data"
cat > "$vm/ssh.conf" <<CONFIG
Host symul-debian-guest
  HostName 127.0.0.1
  Port $port
  User symul-test
  IdentityFile $vm/ssh-key
  UserKnownHostsFile $vm/known-hosts
  StrictHostKeyChecking accept-new
  IdentitiesOnly yes
  BatchMode yes
  ConnectTimeout 3
CONFIG
qemu-system-x86_64 -accel tcg -cpu max -smp 2 -m 4096 -machine pc \
  -bios "$seabios_share/bios-256k.bin" -L "$qemu_share" \
  -vga none -device "VGA,romfile=$seabios_share/vgabios-stdvga.bin" \
  -display none -serial "file:$vm/serial.log" -monitor none -no-reboot \
  -drive "if=virtio,format=qcow2,file=$vm/guest.qcow2,discard=unmap" \
  -drive "if=virtio,format=raw,file=$vm/seed.iso,readonly=on" \
  -netdev "user,id=net0,hostfwd=tcp:127.0.0.1:$port-:22" \
  -device virtio-net-pci,netdev=net0,romfile= > "$vm/qemu.log" 2>&1 &
qemu_pid=$!
cleanup() {
  status=$?
  if (( status != 0 )); then
    tail -n 40 "$vm/serial.log" "$vm/qemu.log" "$vm/provision.log" 2>/dev/null || :
  fi
  kill "$qemu_pid" 2>/dev/null || :
  wait "$qemu_pid" 2>/dev/null || :
}
trap cleanup EXIT
guest=(ssh -F "$vm/ssh.conf")
copy=(scp -q -F "$vm/ssh.conf")
for attempt in {1..90}; do
  if "${guest[@]}" debian@symul-debian-guest 'test -e /var/lib/cloud/instance/boot-finished' > "$vm/ssh.log" 2>&1; then break; fi
  kill -0 "$qemu_pid"
  if (( attempt == 90 )); then cat "$vm/ssh.log"; exit 1; fi
  sleep 2
done

if [[ -n "${SYMUL_VM_OFFLINE_DEBS:-}" ]]; then
  "${guest[@]}" debian@symul-debian-guest 'mkdir -m 700 -p dependencies'
  "${copy[@]}" "$SYMUL_VM_OFFLINE_DEBS"/*.deb debian@symul-debian-guest:dependencies/
  "${guest[@]}" debian@symul-debian-guest 'sudo -n env DEBIAN_FRONTEND=noninteractive dpkg -i "$HOME"/dependencies/*.deb' > "$vm/provision.log" 2>&1
else
  "${guest[@]}" debian@symul-debian-guest 'sudo -n apt-get update &&
   sudo -n env DEBIAN_FRONTEND=noninteractive apt-get -y --no-install-recommends install \
     libasound2t64 libgbm1 libgtk-3-0t64 libnss3 libxss1 libgl1 libxkbcommon0 \
     libxcomposite1 libxdamage1 libxrandr2 libatk1.0-0t64 libatk-bridge2.0-0t64 \
     libatspi2.0-0t64 libglib2.0-bin python3 xauth xdotool x11-utils xvfb fonts-liberation' > "$vm/provision.log" 2>&1
fi
"${guest[@]}" symul-debian-guest 'mkdir -m 700 -p witness/candidate witness/baseline'
"${copy[@]}" -r "$candidate/." symul-debian-guest:witness/candidate/
"${copy[@]}" -r "$baseline/." symul-debian-guest:witness/baseline/
"${copy[@]}" scripts/test-linux-user-install.py scripts/test-debian-first-launch.py scripts/symul-first-use.py symul-debian-guest:witness/
{
  printf 'vm-image-sha512=%s\n' "$image_sha"
  "${guest[@]}" symul-debian-guest bash -s -- "$commit" "$previous" <<'GUEST'
set -euo pipefail
cd witness
test "$(id -u)" = 1000
test "$(id -G)" = 1000
grep -q '^ID=debian$' /etc/os-release
grep -q '^VERSION_ID="13"$' /etc/os-release
grep '^PRETTY_NAME=' /etc/os-release
uname -srm
printf 'guest-ordinary-account=%s\n' "$(id -u)"
test "$(cat /sys/module/apparmor/parameters/enabled)" = Y
printf 'AppArmor=%s\n' "$(cat /sys/module/apparmor/parameters/enabled)"
test "$(cat /proc/sys/kernel/unprivileged_userns_clone)" = 1
printf 'unprivileged-userns=%s\n' "$(cat /proc/sys/kernel/unprivileged_userns_clone)"
(cd candidate && sha256sum --strict --check SHA256SUMS && cat SHA256SUMS)
# Debian mounts /tmp on tmpfs. Keep two installed CEF runtimes and their
# staging copies on the guest disk while testing as the standard account.
mkdir -m 700 "$HOME/witness/tmp"
export TMPDIR="$HOME/witness/tmp"
export SYMUL_X11_NATIVE_CLOSE=1
xvfb-run -a -s '-screen 0 1280x800x24 -nolisten tcp' python3 -BI test-debian-first-launch.py \
  --assets candidate --launcher-source symul-first-use.py --stock-fixture test-linux-user-install.py --commit "$1"
printf 'fresh-candidate-start\n'
xvfb-run -a -s '-screen 0 1280x800x24 -nolisten tcp' python3 -BI test-linux-user-install.py \
  --assets candidate --commit "$1"
printf 'fresh-candidate-pass\n'
printf 'upgrade-start\n'
xvfb-run -a -s '-screen 0 1280x800x24 -nolisten tcp' python3 -BI test-linux-user-install.py \
  --assets baseline --commit "$2" --candidate-assets candidate --candidate-commit "$1" \
  --exercise-installer-update
printf 'upgrade-pass\n'
GUEST
} 2>&1 | tee "$candidate/debian13-vm.log"
python3 -BI scripts/debian-candidate-receipt.py record --work "$work"
"${guest[@]}" debian@symul-debian-guest 'sudo -n systemctl poweroff' || :
