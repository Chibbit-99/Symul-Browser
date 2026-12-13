#!/bin/bash
# Disposable official Ubuntu Server VM for managed DEB native acceptance, not GUI auth.
set -euo pipefail
umask 077
fail() { printf '%s\n' "$*" >&2; exit 1; }
[[ $# == 6 ]] || fail "usage: $0 DISTRO MANAGED_DIR DEB CANDIDATE_RECEIPT EXPECTED_DEB_SHA256 COMMIT"
distro=$1 out=$(realpath -e -- "$2") deb=$(realpath -e -- "$3") candidate=$(realpath -e -- "$4")
sha=$5 commit=$6
case "$distro" in
  24.04) release=noble/release-20261017; image_sha=04e8f2461a16a44e78a370284471f29616cdd9baf1893df25807b71f985b6c94 ;;
  26.04) release=resolute/release-20261129; image_sha=28e6cfe70a195c262710462f8047639f7948b48adcb4a3f1417fe1a53850ab6d ;;
  *) fail "This fixture requires Ubuntu 24.04 or 26.04" ;;
esac
[[ -d "$out" && -f "$deb" && -f "$candidate" ]] || fail "Missing output dir, DEB or candidate receipt"
[[ "$sha" =~ ^[0-9a-f]{64}$ && "$commit" =~ ^[0-9a-f]{40}$ ]] || fail "Invalid package SHA256 or source commit"
[[ ! -e "$out/acceptance.json" && ! -L "$out/acceptance.json" ]] || fail "Refusing to replace acceptance JSON"
printf '%s  %s\n' "$sha" "$deb" | sha256sum --strict --check
fixture=$(dirname -- "$(realpath -e -- "${BASH_SOURCE[0]}")")
for file in test-ubuntu-managed-install.py symul_managed_ubuntu_witness.py test-linux-user-install.py; do
  [[ -f "$fixture/$file" ]] || fail "Missing native fixture dependency: $file"
done
vm=$(mktemp -d "${TMPDIR:-/tmp}/symul-ubuntu-managed.XXXXXXXX")
qemu_pid=
ordinary_pid=
phase="verify signed guest and exact package"
receipt_tmp=
admin=()
cleanup() {
  status=$?
  if (( status != 0 )); then
    printf 'Ubuntu %s fixture failed during %s (exit %s).\n' "$distro" "$phase" "$status" >&2
    tail -n 35 "$vm/serial.log" "$vm/qemu.log" "$vm/connect.log" 2>/dev/null || :
    if [[ -n "$qemu_pid" && ${#admin[@]} -gt 0 ]]; then
      timeout 15 "${admin[@]}" \
        'sudo -n journalctl -k -b --no-pager -o cat --grep="apparmor=.*DENIED.*symul-managed-" -n 15' || :
    fi
  fi
  if [[ -n "$qemu_pid" ]]; then
    kill "$qemu_pid" 2>/dev/null || :
    wait "$qemu_pid" 2>/dev/null || :
  fi
  if [[ -n "$ordinary_pid" ]]; then wait "$ordinary_pid" 2>/dev/null || :; fi
  if [[ -n "$receipt_tmp" ]]; then rm -f -- "$receipt_tmp"; fi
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
qemu-img create -f qcow2 -F qcow2 -b "$vm/ubuntu.img" "$vm/guest.qcow2" 12G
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
qemu-system-x86_64 "${accel[@]}" -smp 2 -m 4096 -machine pc \
  -display none -serial "file:$vm/serial.log" -monitor none \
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

printf 'vm-image-url=%s\nvm-image-sha256=%s\nvm-image-signer=%s\nvm-acceleration=%s\n' \
  "$image_url" "$image_sha" "$cloud_signer" "${accel[1]}"
"${user[@]}" 'umask 077; mkdir witness'
"${copy[@]}" "$deb" symul-test@symul-ubuntu-managed-guest:witness/candidate.deb
"${copy[@]}" "$candidate" symul-test@symul-ubuntu-managed-guest:witness/candidate-receipt.json
"${copy[@]}" "$fixture"/{test-ubuntu-managed-install.py,symul_managed_ubuntu_witness.py,test-linux-user-install.py} \
  symul-test@symul-ubuntu-managed-guest:witness/
"${user[@]}" bash -s -- "$distro" "$sha" <<'GUEST'
set -euo pipefail
umask 077
cd "$HOME/witness"
test "$(id -u)" -ge 1000
test "$(id -u)" = "$(id -ru)"
! id -nG | tr ' ' '\n' | grep -E '^(adm|admin|sudo|root|wheel)$'
. /etc/os-release
test "$ID" = ubuntu && test "$VERSION_ID" = "$1"
printf 'guest-release=%s\n' "$PRETTY_NAME"
uname -srm
dpkg --print-architecture | grep -Fx amd64
printf 'ordinary-test-uid=%s\n' "$(id -u)"
printf '%s  %s\n' "$2" candidate.deb | sha256sum --strict --check
python3 -BI test-ubuntu-managed-install.py baseline --distro "$1" --output baseline.json --disposable-user-home
GUEST

# Package bytes are independently checked again at the guest's root-owned APT path.
"${copy[@]}" "$deb" ubuntu@symul-ubuntu-managed-guest:symul-reviewed-candidate.deb
"${admin[@]}" bash -s -- "$sha" "$commit" <<'ADMIN'
set -euo pipefail
staging=/var/cache/symul-managed-native-witness
test ! -e "$staging" && test ! -L "$staging"
sudo -n install -d -o root -g root -m 0755 "$staging"
sudo -n install -o root -g root -m 0644 "$HOME/symul-reviewed-candidate.deb" "$staging/candidate.deb"
printf '%s  %s\n' "$1" "$staging/candidate.deb" | sha256sum --strict --check
name=$(dpkg-deb -f "$staging/candidate.deb" Package)
test "$name" = symul-ubuntu-managed
if dpkg-query -W "$name" >/dev/null 2>&1; then echo "Candidate already installed" >&2; exit 1; fi
sudo -n apt-get -o DPkg::Lock::Timeout=120 update
# Observe the real dpkg unpack/configure boundary; the unconfigured cohort
# must not expose its exact immutable executable to the ordinary account.
mapfile -t dependencies < <(dpkg-deb -f "$staging/candidate.deb" Depends |
  tr ',' '\n' | awk '{print $1}')
(( ${#dependencies[@]} > 0 ))
for dep in "${dependencies[@]}"; do [[ "$dep" =~ ^[a-z0-9][a-z0-9+.-]+$ ]]; done
sudo -n env DEBIAN_FRONTEND=noninteractive apt-get -o DPkg::Lock::Timeout=120 \
  -y --no-install-recommends install "${dependencies[@]}" \
  libglib2.0-bin xauth xdotool x11-utils xvfb fonts-liberation
sudo -n dpkg --unpack "$staging/candidate.deb"
cohort="/usr/lib/symul/versions/$2"
test "$(sudo -n stat -c '%u:%g:%a' -- "$cohort")" = '0:0:700'
if sudo -n -u symul-test test -x "$cohort/symul"; then
  echo "Unconfigured managed ELF was executable by the ordinary user" >&2; exit 1
fi
test ! -e /etc/apparmor.d/symul-ubuntu-managed
profiles=$(sudo -n cat /sys/kernel/security/apparmor/profiles)
if grep -Fxq -- "symul-managed-$2 (enforce)" <<< "$profiles"; then
  echo "Cohort monitoring observed an unexpected profile before configure" >&2; exit 1
fi
sudo -n dpkg --configure -- "$name"
test "$(stat -c '%u:%g:%a' -- "$cohort")" = '0:0:755'
sudo -n grep -Fxq -- "symul-managed-$2 (enforce)" /sys/kernel/security/apparmor/profiles
ADMIN

phase="launch and wait for the ordinary browser removal checkpoint"
"${user[@]}" bash -s -- "$distro" "$sha" "$commit" <<'GUEST' &
set -euo pipefail
umask 077
cd "$HOME/witness"
test ! -e "$HOME/.Xauthority" && test ! -L "$HOME/.Xauthority"
touch "$HOME/.Xauthority"
xvfb-run -a -f "$HOME/.Xauthority" -s '-screen 0 1280x800x24 -nolisten tcp' \
  python3 -BI test-ubuntu-managed-install.py verify --distro "$1" --sha256 "$2" --commit "$3" \
    --baseline baseline.json --deb candidate.deb --candidate-receipt candidate-receipt.json \
    --output native-acceptance.json --disposable-user-home
profile="$HOME/.local/share/symul-ubuntu-managed/profile"
stat -c '%u:%a:%i:%d' "$profile" > retained-profile.stat
for db in "$profile/Default/Cookies" "$profile/Default/Network/Cookies"; do
  if [[ -f "$db" && ! -L "$db" ]]; then sha256sum -- "$db"; fi
done > retained-profile.sha256
test -s retained-profile.sha256
GUEST

ordinary_pid=$!

# Hold the proved reopened browser while a distinct admin APT attempt must
# refuse for exactly the known live-cohort reason.
for attempt in {1..180}; do
  if "${admin[@]}" 'sudo -n test -f /home/symul-test/witness/live-removal-request' \
      > /dev/null 2>&1; then break; fi
  kill -0 "$ordinary_pid" 2>/dev/null || fail "Ordinary browser fixture exited before requesting live removal."
  (( attempt < 180 )) || fail "The owned browser did not reach the live removal checkpoint."
  sleep 2
done
phase="verify the live package removal refusal"
"${admin[@]}" bash -s -- "$commit" <<'ADMIN'
set -euo pipefail
die() { printf 'Live removal check: %s\n' "$*" >&2; exit 1; }
request=$(sudo -n /usr/bin/python3 -BI - "$1" <<'PY'
import os, pathlib, pwd, re, stat, sys
commit = sys.argv[1]
target = pathlib.Path("/home/symul-test/witness/live-removal-request")
with os.fdopen(os.open(target, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK), "rb") as stream:
    info = os.fstat(stream.fileno())
    uid = pwd.getpwnam("symul-test").pw_uid
    if not (stat.S_ISREG(info.st_mode) and info.st_uid == uid
            and stat.S_IMODE(info.st_mode) == 0o600 and 0 < info.st_size <= 100):
        sys.exit("Ordinary client's live removal request was not an exact owned file.")
    raw = stream.read(101).decode("ascii")
match = re.fullmatch(r"([0-9a-f]{40}) ([1-9][0-9]{0,9}) ([1-9][0-9]{0,19})\n", raw)
if not match or match[1] != commit:
    sys.exit("Live removal request was not for this cohort.")
proc = pathlib.Path("/proc") / match[2]
status_uid = next(line for line in (proc / "status").read_text().splitlines()
                  if line.startswith("Uid:")).split()[1]
start = (proc / "stat").read_text().rpartition(") ")[2].split()[19]
if (int(status_uid) != uid or start != match[3]
    or os.readlink(proc / "exe") != f"/usr/lib/symul/versions/{commit}/symul"
    or (proc / "attr/current").read_text().strip() != f"symul-managed-{commit} (enforce)"):
    sys.exit("The live removal target did not match the protected browser.")
print(raw.rstrip("\n"))
PY
)
apt_rc=0
sudo -n env LC_ALL=C DEBIAN_FRONTEND=noninteractive apt-get \
    -o Dpkg::Use-Pty=0 -o DPkg::Lock::Timeout=120 \
    -y remove symul-ubuntu-managed > "$HOME/live-remove.log" 2>&1 || apt_rc=$?
if (( apt_rc == 0 )); then
  tail -n 35 -- "$HOME/live-remove.log" >&2
  die "APT removed a live managed browser"
fi
if ! grep -Fxq -- 'symul-ubuntu-managed: close all managed Symul Browser windows before removal' "$HOME/live-remove.log"; then
  tail -n 35 -- "$HOME/live-remove.log" >&2
  die "APT returned $apt_rc without the exact live-window refusal"
fi
package_status=$(dpkg-query -W -f='${db:Status-Status}' symul-ubuntu-managed) ||
  die "package is missing after the expected refusal"
[[ "$package_status" == installed ]] || die "package status after refusal was $package_status"
[[ "$(stat -c '%u:%g:%a' -- "/usr/lib/symul/versions/$1")" == '0:0:755' ]] ||
  die "managed cohort did not remain accessible after refusal"
sudo -n grep -Fxq -- "symul-managed-$1 (enforce)" /sys/kernel/security/apparmor/profiles ||
  die "exact managed policy was not enforced after refusal"
echo "Live removal refused; package, cohort, and policy are intact."
printf '%s\n' "$request" > "$HOME/removal-refused"
# The ordinary witness treats a visible receipt as complete. Stage the copy
# first; publish it atomically without replacing any existing receipt.
receipt_dir=/var/cache/symul-managed-native-witness
receipt_tmp=$(sudo -n mktemp -- "$receipt_dir/.removal-refused.XXXXXX")
trap 'sudo -n rm -f -- "$receipt_tmp"' EXIT
sudo -n install -o root -g root -m 0644 "$HOME/removal-refused" "$receipt_tmp"
sudo -n ln -T -- "$receipt_tmp" "$receipt_dir/removal-refused"
ADMIN
phase="verify same browser remains protected and closes normally"
wait "$ordinary_pid" || fail "The ordinary fixture failed after the APT refusal."
ordinary_pid=

# Remove the tested package normally, not by deleting or changing any policy ourselves.
phase="remove the closed browser and refuse same-boot reinstallation"
"${admin[@]}" bash -s -- "$commit" <<'ADMIN'
set -euo pipefail
sudo -n env DEBIAN_FRONTEND=noninteractive apt-get -o DPkg::Lock::Timeout=120 -y remove symul-ubuntu-managed
if dpkg-query -W -f='${db:Status-Status}\n' symul-ubuntu-managed 2>/dev/null | grep -Fx installed; then
  echo "Candidate still installed after uninstall" >&2; exit 1
fi
for path in /usr/bin/symul-managed /usr/share/applications/org.symul.ManagedBrowser.desktop \
  /etc/apparmor.d/symul-ubuntu-managed "/usr/lib/symul/versions/$1/symul"; do
  test ! -e "$path" && test ! -L "$path"
done
# Removing the disk policy must not unconfine processes that raced prerm.
sudo -n grep -Fxq -- "symul-managed-$1 (enforce)" /sys/kernel/security/apparmor/profiles
if sudo -n dpkg --unpack /var/cache/symul-managed-native-witness/candidate.deb \
    > "$HOME/stale-policy-reinstall.log" 2>&1; then
  echo "Same-label reinstall unexpectedly accepted the retired policy" >&2; exit 1
fi
grep -Fxq -- 'symul-ubuntu-managed: a registered policy is still retained; reboot before reinstall.' \
  "$HOME/stale-policy-reinstall.log"
for path in /usr/bin/symul-managed /usr/share/applications/org.symul.ManagedBrowser.desktop \
  /etc/apparmor.d/symul-ubuntu-managed "/usr/lib/symul/versions/$1/symul"; do
  test ! -e "$path" && test ! -L "$path"
done
sudo -n grep -Fxq -- "symul-managed-$1 (enforce)" /sys/kernel/security/apparmor/profiles
ADMIN

"${user[@]}" bash -s -- "$distro" <<'GUEST'
set -euo pipefail
cd "$HOME/witness"
test "$(stat -c '%u:%a:%i:%d' "$HOME/.local/share/symul-ubuntu-managed/profile")" = "$(cat retained-profile.stat)"
sha256sum --strict --check retained-profile.sha256
# dpkg remove may leave non-installed bookkeeping. Recheck the exact policy
# probe, without pretending a guest after install/removal is a fresh image.
python3 -BI - "$1" <<'PY'
import json, pathlib, runpy, sys
read_policy = runpy.run_path("test-ubuntu-managed-install.py")["read_policy"]
if read_policy(sys.argv[1]) != json.loads(pathlib.Path("baseline.json").read_text()):
    sys.exit("Stock AppArmor/userns policy changed after managed package removal.")
PY
GUEST
phase="reboot the disposable guest after removal"
# Reboot only this disposable QEMU guest. The old process context is gone
# and the usual AppArmor loader must not rediscover the removed disk copy.
old_boot=$("${admin[@]}" 'cat /proc/sys/kernel/random/boot_id')
"${admin[@]}" 'sudo -n systemctl reboot' || :
for attempt in {1..120}; do
  new_boot=$("${admin[@]}" 'cat /proc/sys/kernel/random/boot_id' 2>/dev/null) || new_boot=
  if [[ -n "$new_boot" && "$new_boot" != "$old_boot" ]] &&
      "${admin[@]}" 'systemctl is-active --quiet apparmor'; then break; fi
  kill -0 "$qemu_pid"
  (( attempt < 120 )) || fail "Rebooted fixture did not restore the unchanged AppArmor service."
  sleep 2
done
"${admin[@]}" bash -s -- "$commit" <<'ADMIN'
set -euo pipefail
test ! -e /etc/apparmor.d/symul-ubuntu-managed && test ! -L /etc/apparmor.d/symul-ubuntu-managed
profiles=$(sudo -n cat /sys/kernel/security/apparmor/profiles)
if grep -Eq "^symul-managed-$1 \([a-z]+\)$" <<< "$profiles"; then
  echo "The retired managed profile reappeared after reboot" >&2; exit 1
fi
ADMIN
"${user[@]}" bash -s -- "$distro" <<'GUEST'
set -euo pipefail
cd "$HOME/witness"
test "$(stat -c '%u:%a:%i:%d' "$HOME/.local/share/symul-ubuntu-managed/profile")" = "$(cat retained-profile.stat)"
sha256sum --strict --check retained-profile.sha256
python3 -BI - "$1" <<'PY'
import json, pathlib, runpy, sys
stock = runpy.run_path("test-ubuntu-managed-install.py")["read_policy"]
before = json.loads(pathlib.Path("baseline.json").read_text())
after = stock(sys.argv[1])
if before.pop("boot_digest") == after.pop("boot_digest") or before != after:
    sys.exit("Managed uninstall/reboot did not preserve the original stock restrictions.")
PY
GUEST
"${copy[@]}" symul-test@symul-ubuntu-managed-guest:witness/native-acceptance.json "$vm/native-acceptance.json"
receipt_tmp=$(mktemp "$out/.acceptance.XXXXXXXX.json")
if ! python3 - "$vm/native-acceptance.json" "$candidate" "$distro" "$sha" "$commit" "$image_sha" "$image_url" "$cloud_signer" "${accel[1]}" > "$receipt_tmp" <<'PY'
import hashlib, json, pathlib, sys
native, candidate, distro, sha, commit, image_sha, image_url, cloud_signer, accel = sys.argv[1:]
receipt = json.loads(pathlib.Path(native).read_bytes())
candidate_bytes = pathlib.Path(candidate).read_bytes()
if not (receipt.get("schema") == "symul-ubuntu-managed/1"
        and receipt.get("commit") == commit and receipt.get("candidate_sha256") == sha
        and receipt.get("candidate_receipt_sha256") == hashlib.sha256(candidate_bytes).hexdigest()
        and json.loads(candidate_bytes).get("ubuntu") == distro
        and receipt.get("shared_ordinary_profile") is True and receipt.get("cookie_reopen") is True
        and [launch.get("live_removal_refused_same_browser_responsive")
             for launch in receipt.get("launches", [])] == [False, True]
        and all(launch.get("witness") and launch.get("actual_desktop_entry") ==
                "org.symul.ManagedBrowser.desktop" for launch in receipt.get("launches", []))
        and [(launch.get("launch"), launch.get("real_js"), launch.get("shutdown"))
             for launch in receipt.get("launches", [])] == [("first", True, True), ("reopen", True, True)]):
    sys.exit("Native witness not bound to this exact candidate and both browser runs.")
receipt["clean_ubuntu_server_vm"] = {"image": image_url, "image_sha256": image_sha,
                                     "image_signer": cloud_signer, "accelerator": accel,
                                     "distro": distro}
receipt["package_removed_profile_preserved"] = True
receipt["package_lifecycle"] = {
    "unpacked_cohort_root_only": True,
    "live_removal_refused_same_browser_responsive": True,
    "same_boot_policy_retained": True,
    "same_boot_reinstall_refused": True,
    "reboot_managed_policy_absent_stock_policy_preserved": True,
}
receipt["graphical_install_authentication_tested"] = False
print(json.dumps(receipt, indent=2, sort_keys=True))
PY
then
  rm -f -- "$receipt_tmp"
  fail "Did not produce an exact candidate acceptance receipt."
fi
ln -- "$receipt_tmp" "$out/acceptance.json"
rm -- "$receipt_tmp"
printf 'Verified managed Ubuntu %s native install/reopen/uninstall receipt: %s\n' "$distro" "$out/acceptance.json"
