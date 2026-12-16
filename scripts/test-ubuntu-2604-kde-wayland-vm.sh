#!/bin/bash
# Verified signed disposable 26.04 KDE desktop guest; does not publish.
set -euo pipefail
umask 077
fail() { printf '%s\n' "$*" >&2; exit 1; }
[[ $# == 6 && $1 == --disposable-kde-guest ]] ||
  fail "usage: $0 --disposable-kde-guest OUTPUT DEB PRODUCER SHA256 COMMIT"
distro=26.04 release=resolute/release-20261129
image_sha=28e6cfe70a195c262710462f8047639f7948b48adcb4a3f1417fe1a53850ab6d
out=$(realpath -e -- "$2") deb=$(realpath -e -- "$3") candidate=$(realpath -e -- "$4")
sha=$5 commit=$6
target="$out/kde-wayland.json"
[[ -d "$out" && -f "$deb" && -f "$candidate" && ! -e "$target" && ! -L "$target" ]] ||
  fail "Missing candidate inputs, or Wayland receipt already exists."
[[ "$sha" =~ ^[0-9a-f]{64}$ && "$commit" =~ ^[0-9a-f]{40}$ ]] || fail "Invalid package binding."
printf '%s  %s\n' "$sha" "$deb" | sha256sum --strict --check
fixture=$(dirname -- "$(realpath -e -- "$0")")
vm=$(mktemp -d /tmp/symul-kde.XXXXXXXX)
qemu_pid= receipt_tmp=
cleanup() {
  status=$?
  if [[ -n "$qemu_pid" ]]; then kill "$qemu_pid" 2>/dev/null || :; wait "$qemu_pid" 2>/dev/null || :; fi
  if [[ -n "$receipt_tmp" ]]; then rm -f -- "$receipt_tmp"; fi
  if (( status != 0 )); then tail -n 15 "$vm/qemu.log" "$vm/connect.log" 2>/dev/null || :; fi
  rm -rf -- "$vm"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

image_base="https://cloud-images.ubuntu.com/releases/$release"
image_name="ubuntu-$distro-server-cloudimg-amd64.img"
image_url="$image_base/$image_name"
cloud_keyring=/usr/share/keyrings/ubuntu-cloudimage-keyring.gpg
cloud_signer=D2EB44626FDDC30B513D5BB71A5D6C4C7DB87C81
[[ -r "$cloud_keyring" ]] || fail "Missing Ubuntu Cloud Image public keyring; install ubuntu-keyring on the controller."
download=(curl --fail --silent --show-error --location --proto '=https' --proto-redir '=https'
          --retry 2 --max-time 420)
"${download[@]}" "$image_base/SHA256SUMS" --output "$vm/SHA256SUMS"
"${download[@]}" "$image_base/SHA256SUMS.gpg" --output "$vm/SHA256SUMS.gpg"
mkdir -m 0700 "$vm/gpgv"
gpgv --homedir "$vm/gpgv" --keyring "$cloud_keyring" --status-fd 1 \
  "$vm/SHA256SUMS.gpg" "$vm/SHA256SUMS" > "$vm/signature.status"
awk -v signer="$cloud_signer" '
  $1 == "[GNUPG:]" && $2 == "VALIDSIG" && ($3 == signer || $12 == signer) { ++valid }
  END { exit valid != 1 }
' "$vm/signature.status" || fail "Official Ubuntu Cloud Image signer did not attest the exact dated manifest."
awk -v name="*$image_name" -v digest="$image_sha" '
  $2 == name { ++found; if ($1 == digest) ++matched }
  END { exit !(found == 1 && matched == 1) }
' "$vm/SHA256SUMS" || fail "The signed Ubuntu image entry disagrees with the checked-in digest."
"${download[@]}" "$image_url" --output "$vm/ubuntu.img"
printf '%s  %s\n' "$image_sha" "$vm/ubuntu.img" | sha256sum --strict --check
qemu-img create -f qcow2 -F qcow2 -b "$vm/ubuntu.img" "$vm/guest.qcow2" 22G
ssh-keygen -q -t ed25519 -N '' -C symul-disposable-guest -f "$vm/ssh-key"
key=$(cat "$vm/ssh-key.pub")
cat > "$vm/meta-data" <<'META'
instance-id: symul-ubuntu-managed-disposable
local-hostname: symul-ubuntu-managed-test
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
genisoimage -quiet -output "$vm/seed.iso" -volid CIDATA -joliet -rock "$vm/meta-data" "$vm/user-data"
port=$(python3 -c 'import socket; s=socket.socket(); s.bind(("127.0.0.1",0)); print(s.getsockname()[1])')
cat > "$vm/ssh.conf" <<CONFIG
Host symul-ubuntu-managed-guest
  HostName 127.0.0.1
  Port $port
  UserKnownHostsFile "$vm/known-hosts"
  GlobalKnownHostsFile /dev/null
  IdentityFile "$vm/ssh-key"
  StrictHostKeyChecking accept-new
  IdentitiesOnly yes
  BatchMode yes
  ConnectTimeout 3
  ServerAliveInterval 10
  ServerAliveCountMax 3
CONFIG
# Explicit emulation fallback is selected before startup, never on test failure.
accel=(-accel tcg -cpu max)
if [[ -r /dev/kvm && -w /dev/kvm ]]; then accel=(-accel kvm -cpu host); fi
qemu-system-x86_64 "${accel[@]}" -smp 4 -m 6144 -machine pc \
  -vga virtio -display none -qmp "unix:$vm/qmp,server=on,wait=off" -serial "file:$vm/serial.log" -monitor none \
  -drive "if=virtio,format=qcow2,file=$vm/guest.qcow2,discard=unmap" \
  -drive "if=virtio,format=raw,file=$vm/seed.iso,readonly=on" \
  -netdev "user,id=net0,hostfwd=tcp:127.0.0.1:$port-:22" \
  -device virtio-net-pci,netdev=net0,romfile= > "$vm/qemu.log" 2>&1 &
qemu_pid=$!
admin=(ssh -F "$vm/ssh.conf" ubuntu@symul-ubuntu-managed-guest)
user=(ssh -F "$vm/ssh.conf" symul-test@symul-ubuntu-managed-guest)
copy=(scp -q -F "$vm/ssh.conf")
for attempt in {1..120}; do
  if "${admin[@]}" 'test -e /var/lib/cloud/instance/boot-finished' > "$vm/connect.log" 2>&1; then break; fi
  kill -0 "$qemu_pid"
  (( attempt < 120 )) || fail "Cloud-init did not finish in the disposable Ubuntu guest."
  sleep 2
done


printf 'Signed Ubuntu %s guest confirmed (%s).\n' "$distro" "$image_sha"
"${user[@]}" 'umask 077; mkdir witness wayland-witness'
"${copy[@]}" "$deb" symul-test@symul-ubuntu-managed-guest:witness/candidate.deb
"${copy[@]}" "$candidate" symul-test@symul-ubuntu-managed-guest:witness/producer.json
"${copy[@]}" "$fixture"/{test-ubuntu-managed-install.py,symul_managed_ubuntu_witness.py,test-linux-user-install.py,test-ubuntu-managed-kde-wayland.py} \
  symul-test@symul-ubuntu-managed-guest:witness/
"${user[@]}" bash -s -- "$sha" "$commit" <<'GUEST'
set -euo pipefail
umask 077
cd "$HOME/witness"
printf '%s  %s\n' "$1" candidate.deb | sha256sum --strict --check
cat > after-login <<SCRIPT
#!/bin/bash
set -euo pipefail
umask 077
cd /home/symul-test/witness
touch started
if /usr/bin/python3 -BI test-ubuntu-managed-kde-wayland.py --disposable-kde-guest \\
    candidate.deb $1 $2 producer.json /home/symul-test/wayland-witness \\
    >guest-stderr.log 2>&1; then
    touch succeeded
else
    touch failed
    exit 1
fi
SCRIPT
chmod 700 after-login
GUEST

"${copy[@]}" "$deb" ubuntu@symul-ubuntu-managed-guest:symul-reviewed-candidate.deb
"${admin[@]}" bash -s -- "$sha" "$commit" <<'ADMIN'
set -euo pipefail
staging=/var/cache/symul-managed-native-witness
test ! -e "$staging"
sudo -n install -d -o root -g root -m 0755 "$staging"
sudo -n install -o root -g root -m 0644 "$HOME/symul-reviewed-candidate.deb" "$staging/candidate.deb"
printf '%s  %s\n' "$1" "$staging/candidate.deb" | sha256sum --strict --check
test "$(dpkg-deb -f "$staging/candidate.deb" Package)" = symul-ubuntu-managed
if dpkg-query -W symul-ubuntu-managed >/dev/null 2>&1; then exit 1; fi
sudo -n apt-get update
sudo -n env DEBIAN_FRONTEND=noninteractive apt-get -o DPkg::Lock::Timeout=120 -y \
    install kde-plasma-desktop plasma-session-wayland sddm sddm-theme-breeze kwin-wayland \
    xserver-xorg xwayland python3-gi \
    gir1.2-glib-2.0 libglib2.0-bin libgl1-mesa-dri "$staging/candidate.deb"
test "$(dpkg-query -W -f='${Version}' symul-ubuntu-managed)" = "$(dpkg-deb -f "$staging/candidate.deb" Version)"
sudo -n grep -Fxq -- "symul-managed-$2 (enforce)" /sys/kernel/security/apparmor/profiles
wayland=/usr/share/wayland-sessions/plasma.desktop
[[ -f "$wayland" && ! -L "$wayland" ]]
dpkg-query -S "$wayland" | grep -Ex 'plasma-session-wayland(:amd64)?: /usr/share/wayland-sessions/plasma[.]desktop'
grep -Eq '^Exec=(.*[[:space:]/])?startplasma-wayland([[:space:]]|$)' "$wayland"
# Linux registers the DRM card under the VirtIO device's PCI parent
# (virtgpu_drv.c passes vdev->dev.parent to drm_dev_alloc). Require
# the actual character device and a GPU child bound to the VirtIO driver.
device_ok=false
for drm in /sys/class/drm/card[0-9]*; do
  [[ "${drm##*/}" =~ ^card[0-9]+$ && -c "/dev/dri/${drm##*/}" ]] || continue
  parent=$(readlink -e -- "$drm/device") || continue
  for vdev in "$parent"/virtio[0-9]*; do
    [[ -r "$vdev/device" ]] || continue
    read -r kind < "$vdev/device" || continue
    [[ $kind == 0x0010 ]] || continue
    driver=$(readlink -e -- "$vdev/driver") || continue
    if [[ $driver == /sys/bus/virtio/drivers/virtio_gpu ]]; then
      printf 'Guest DRM ready: %s uses %s via %s.\n' "${drm##*/}" "${driver##*/}" "${vdev##*/}"
      device_ok=true
      break 2
    fi
  done
done
"$device_ok" || {
  printf 'Guest kernel %s has no DRM card backed by a bound VirtIO GPU.\n' "$(uname -r)" >&2
  for vdev in /sys/bus/virtio/devices/virtio[0-9]*; do
    [[ -r "$vdev/device" ]] || continue
    driver=$(readlink -e -- "$vdev/driver" || :)
    printf 'Guest %s device=%s driver=%s\n' "${vdev##*/}" "$(cat -- "$vdev/device")" "${driver##*/}" >&2
  done
  exit 1
}
# Use the package's stock, special PAM service for auto-login. The guest
# account remains password-locked and ordinary; no PAM or AppArmor edits.
passwd_status=$(sudo -n passwd -S symul-test)
[[ $(awk '{print $2}' <<< "$passwd_status") == L ]]
sudo -n dpkg-query -S /etc/pam.d/sddm-autologin | grep -Fx 'sddm: /etc/pam.d/sddm-autologin'
sudo -n install -d -o root -g root -m 0755 /etc/sddm.conf.d
[[ ! -e /etc/sddm.conf.d/99-symul-disposable-guest.conf ]]
printf '[Autologin]\nUser=symul-test\nSession=%s\nRelogin=false\n' "${wayland##*/}" |
    sudo -n tee /etc/sddm.conf.d/99-symul-disposable-guest.conf >/dev/null
sudo -n systemctl restart sddm
systemctl is-active --quiet sddm
ADMIN

if ! python3 -BI "$fixture/drive-ubuntu-managed-kde-qmp.py" "$vm/qmp" "$vm/ssh.conf"; then
  # Stage-specific test errors only; avoid raw desktop logs or environment.
  timeout 12 "${user[@]}" 'test -f witness/guest-stderr.log && cat witness/guest-stderr.log' \
    | sed -nE '/^KDE witness phase: (seat|policy-baseline|policy-ordinary-seat|policy-kernel|policy-negative-control|package-identity|package-metadata|package-archive|installed-package-bytes|installed-policy-and-entry|producer-receipt|profile|loopback|launch-[12]|browser-pid-[12]|active-window-[12]|socket-[12])$/p;
      /^KDE profile input: (source|home|local|data|managed-root|profile) [a-z][a-z-]* mode=([0-7]{4}|unknown)$/p;
      /^KDE launch (output|process): [a-z][a-z-]*$/p;
      /^KDE witness failure: [A-Za-z][A-Za-z0-9_]*$/p;
      /^(RuntimeError|TimeoutError|FileNotFoundError|PermissionError|gi[.]repository[.]GLib[.]GError): /p' \
    | tail -n 32 | cut -c 1-200 >&2 || :
  timeout 12 "${admin[@]}" 'sudo -n journalctl -k -b --no-pager -o cat -n 8 \
    --grep="apparmor=.*DENIED.*symul-managed-" | sed -E "s|/home/symul-test/[^ ]*|[fixture-home]|g"' >&2 || :
  fail "No exact native Wayland acceptance receipt."
fi
"${copy[@]}" symul-test@symul-ubuntu-managed-guest:wayland-witness/kde-wayland.json "$vm/native.json"
receipt_tmp=$(mktemp "$out/.kde-wayland.XXXXXXXX")
python3 -BI - "$vm/native.json" "$candidate" "$sha" "$commit" "$image_sha" "$image_url" "$cloud_signer" "${accel[1]}" \
  >"$receipt_tmp" <<'PY'
import hashlib, json, pathlib, sys
native, producer, sha, commit, image, url, signer, accel = sys.argv[1:]
data = json.loads(pathlib.Path(native).read_bytes())
assert data.get("schema") == 1 and data.get("tested_commit") == commit and data.get("deb_sha256") == sha
assert data.get("producer_sha256") == hashlib.sha256(pathlib.Path(producer).read_bytes()).hexdigest()
assert all(data.get(key) is True for key in
           ("desktop_entry", "kwin_wayland_socket_and_owned_window", "loopback_javascript",
            "exact_profile_reopen_cookie", "normal_close", "stock_policy_unchanged"))
assert data.get("sandbox") and data.get("seat", {}).get("Type") == "wayland"
data["guest"] = {"ubuntu": "26.04", "sha256": image, "url": url, "signer": signer, "accelerator": accel}
data["graphical_install_authentication_tested"] = False
data["disposable_sddm_autologin"] = True
print(json.dumps(data, sort_keys=True, indent=2))
PY
ln -T -- "$receipt_tmp" "$target"
printf 'Verified native managed KDE Wayland launch: %s\n' "$target"
