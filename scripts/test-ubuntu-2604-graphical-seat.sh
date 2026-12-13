#!/usr/bin/env bash
# Disposable pinned Ubuntu 26.04 graphical guest. By default proves only the
# real local LightDM/Xorg seat, native GTK, and stock PackageKit capability.
# With --packagekit, additionally denies and then approves the one pinned
# public prerelease in this guest and verifies the resulting native browser.
set -euo pipefail
[[ $- != *x* ]] || { echo 'Do not run the guest credential fixture with shell tracing.' >&2; exit 2; }
umask 077
fail() { printf '%s\n' "$*" >&2; exit 1; }
[[ ( $# == 4 || $# == 5 || $# == 6 ) && "$1" =~ ^[a-f0-9]{40}$ && "$3" =~ ^[a-f0-9]{64}$ ]] ||
  fail "usage: $0 EXACT_COMMIT APPIMAGE SHA256 /fresh/receipt.json [--packagekit [--with-uninstall]]"
commit=$1 image=$(realpath -e -- "$2") digest=$3 out=$4
package=false uninstall=false
if (( $# >= 5 )); then
  [[ "$5" == --packagekit ]] || fail "Unsupported extra option."
  package=true
fi
if [[ $# == 6 ]]; then
  [[ "$6" == --with-uninstall ]] || fail "Unsupported extra option."
  uninstall=true
fi
[[ "$out" == /* && ! -e "$out" && ! -L "$out" ]] || fail "Use a fresh absolute receipt path."
[[ -f "$image" && "$(basename -- "$image")" == Symul-Launcher-x86_64.AppImage ]] ||
  fail "Pass the exact built launcher AppImage."
printf '%s  %s\n' "$digest" "$image" | sha256sum --strict --check
python3 -BI - "$image" "$commit" "$digest" <<'IMAGE_RECEIPT'
import json, pathlib, sys
image, commit, sha = pathlib.Path(sys.argv[1]), sys.argv[2], sys.argv[3]
r = image.with_name("launcher-appimage.json")
assert not r.is_symlink() and 0 < r.stat().st_size < 16 * 1024, "Use the exact launcher producer receipt."
d = json.loads(r.read_bytes())
assert d["schema"] == 1 and d["commit"] == commit and d["sha256"] == sha
assert d["filename"] == image.name and d["size"] == image.stat().st_size
assert d["native_fuse_launch"] is True
IMAGE_RECEIPT
repo=$(git -C "$(dirname -- "$0")" rev-parse --show-toplevel)
[[ "$(git -C "$repo" rev-parse HEAD)" == "$commit" ]] || fail "The fixture must run from the exact reviewed checkout."
fixtures=(test-native-launcher-gtk.py symul-ubuntu-packagekit.py)
if "$package"; then
  fixtures+=(test-ubuntu-2604-graphical-packagekit.py test-ubuntu-managed-install.py
            symul_managed_ubuntu_witness.py test-linux-user-install.py)
fi
if "$uninstall"; then fixtures+=(test-ubuntu-2604-graphical-uninstall.py); fi
for file in "${fixtures[@]}"; do
  git -C "$repo" diff --quiet HEAD -- "scripts/$file" || fail "Unreviewed local witness changes."
  git -C "$repo" cat-file -e "$commit:scripts/$file" || fail "Missing exact witness source."
done
for cmd in qemu-img qemu-system-x86_64 genisoimage ssh scp ssh-keygen gpgv python3 curl; do
  command -v "$cmd" >/dev/null || fail "Missing noninteractive host prerequisite: $cmd"
done
cloud_keyring=/usr/share/keyrings/ubuntu-cloudimage-keyring.gpg
[[ -r "$cloud_keyring" ]] || fail "Missing trusted Ubuntu cloud-image keyring."
work=$(mktemp -d "${TMPDIR:-/tmp}/symul-xorg-seat.XXXXXXXX")
vm=
phase=preflight
admin=()
cleanup() {
  code=$?
  if (( code != 0 )); then
    printf '26.04 graphical phase one stopped during %s (exit %s).\n' "$phase" "$code" >&2
    tail -n 40 "$work/qemu.log" "$work/serial.log" 2>/dev/null || :
    if [[ "$phase" == local-pam-* ]]; then tail -n 15 "$work/greeter-probe.log" 2>/dev/null || :; fi
    if [[ -n "$vm" && "${#admin[@]}" -gt 0 ]]; then
      timeout 12 "${admin[@]}" \
        'sudo -n journalctl -b -u lightdm -u polkit --no-pager -n 30; sudo -n cat /home/symul-test/witness/error.log 2>/dev/null || :' \
        || :
      if [[ "$phase" == local-pam-* ]]; then
        timeout 12 "${admin[@]}" 'loginctl list-sessions --no-legend; sudo -n tail -n 35 /var/log/lightdm/seat0-greeter.log /var/log/lightdm/x-0.log /var/log/lightdm/lightdm.log' || :
      fi
    fi
  fi
  if [[ -n "$vm" ]]; then kill "$vm" 2>/dev/null || :; wait "$vm" 2>/dev/null || :; fi
  rm -rf -- "$work"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
free=$(df -PB1 "$work" | awk 'NR==2 {print $4}')
[[ "$free" =~ ^[0-9]+$ ]] && (( free >= 7 * 1024**3 )) || fail "Require 7 GiB free in a dedicated VM-only job."

phase=signed-cloud-image
base=https://cloud-images.ubuntu.com/releases/resolute/release-20261129
name=ubuntu-26.04-server-cloudimg-amd64.img
cloud_sha=28e6cfe70a195c262710462f8047639f7948b48adcb4a3f1417fe1a53850ab6d
cloud_signer=D2EB44626FDDC30B513D5BB71A5D6C4C7DB87C81
download=(curl --fail --silent --show-error --location --proto '=https' --proto-redir '=https'
          --retry 2 --max-time 420)
"${download[@]}" -o "$work/SHA256SUMS" "$base/SHA256SUMS"
"${download[@]}" -o "$work/SHA256SUMS.gpg" "$base/SHA256SUMS.gpg"
mkdir -m 0700 "$work/gpgv"
gpgv --homedir "$work/gpgv" --keyring "$cloud_keyring" --status-fd 1 \
  "$work/SHA256SUMS.gpg" "$work/SHA256SUMS" > "$work/verified"
awk -v signer="$cloud_signer" '$1=="[GNUPG:]" && $2=="VALIDSIG" && ($3==signer || $12==signer) {++n}
  END {exit n!=1}' "$work/verified"
awk -v name="*$name" -v sha="$cloud_sha" '$2==name {++n; if ($1==sha) ++ok}
  END {exit n!=1 || ok!=1}' "$work/SHA256SUMS"
"${download[@]}" -o "$work/cloud.img" "$base/$name"
printf '%s  %s\n' "$cloud_sha" "$work/cloud.img" | sha256sum --strict --check
qemu-img create -f qcow2 -F qcow2 -b "$work/cloud.img" "$work/guest.qcow2" 12G
ssh-keygen -q -t ed25519 -N '' -f "$work/ssh"
key=$(cat "$work/ssh.pub")
cat >"$work/meta-data" <<'META'
instance-id: symul-resolute-local-seat
local-hostname: symul-graphical-fixture
META
cat >"$work/user-data" <<DATA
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
genisoimage -quiet -output "$work/seed.iso" -volid CIDATA -joliet -rock "$work/meta-data" "$work/user-data"
port=$(python3 -BI -c 'import socket; x=socket.socket(); x.bind(("127.0.0.1",0)); print(x.getsockname()[1])')
cat > "$work/ssh.conf" <<CFG
Host fixture
  HostName 127.0.0.1
  Port $port
  UserKnownHostsFile "$work/known"
  GlobalKnownHostsFile /dev/null
  IdentityFile "$work/ssh"
  StrictHostKeyChecking accept-new
  IdentitiesOnly yes
  BatchMode yes
  ConnectTimeout 3
CFG
phase=boot
accel=(-accel tcg -cpu max)
accel_label=tcg
if [[ -r /dev/kvm && -w /dev/kvm ]]; then accel=(-accel kvm -cpu host); accel_label=kvm; fi
qemu-system-x86_64 "${accel[@]}" -machine pc -smp 2 -m 4096 -vga virtio \
  -display none -qmp "unix:$work/qmp,server=on,wait=off" -monitor none -serial "file:$work/serial.log" \
  -drive "if=virtio,format=qcow2,file=$work/guest.qcow2,discard=unmap" \
  -drive "if=virtio,format=raw,file=$work/seed.iso,readonly=on" \
  -netdev "user,id=net0,hostfwd=tcp:127.0.0.1:$port-:22" -device virtio-net-pci,netdev=net0 \
  > "$work/qemu.log" 2>&1 &
vm=$!
admin=(ssh -F "$work/ssh.conf" ubuntu@fixture)
user=(ssh -F "$work/ssh.conf" symul-test@fixture)
until timeout 7 "${admin[@]}" 'test -e /var/lib/cloud/instance/boot-finished' >"$work/connect" 2>&1; do
  kill -0 "$vm"; (( SECONDS < 800 )) || fail "Disposable guest did not boot."; sleep 2
done

phase=stock-graphical-prerequisites
timeout 1200 "${admin[@]}" bash -se -- "$uninstall" <<'APT'
set -euo pipefail
addons=()
if [[ "$1" == true ]]; then addons+=(nftables); fi
. /etc/os-release
[[ "$ID" == ubuntu && "$VERSION_ID" == 26.04 ]]
baseline() {
  cat /sys/module/apparmor/parameters/enabled \
    /proc/sys/kernel/apparmor_restrict_unprivileged_userns \
    /proc/sys/kernel/unprivileged_userns_clone
}
[[ "$(baseline)" == $'Y\n1\n1' ]]
# Run no GUI program as this provisioning account. No policy edit or browser install.
sudo -n apt-get -o Acquire::Retries=2 -o Acquire::http::Timeout=20 update
sudo -n env DEBIAN_FRONTEND=noninteractive apt-get -y --no-install-recommends --no-remove \
  -o DPkg::Lock::Timeout=180 install xserver-xorg xserver-xorg-input-libinput xauth xdotool x11-utils libxres1 \
  lightdm lightdm-gtk-greeter accountsservice xfce4-session xfwm4 xfce4-panel xfdesktop4 \
  xfce-polkit dbus-user-session packagekit fuse3 python3-gi gir1.2-gtk-3.0 \
  gir1.2-atspi-2.0 at-spi2-core libgl1-mesa-dri fonts-liberation "${addons[@]}"
[[ "$(baseline)" == $'Y\n1\n1' ]]
# Native close checks WM_DELETE_WINDOW with xprop, provided by x11-utils.
[[ -x /usr/bin/xprop ]] || { echo 'Missing stock xprop for the exact owned X11 browser close.' >&2; exit 1; }
# A cloud kernel can omit DRM. Fail explicitly; do not emulate with Xvfb/dummy Xorg.
modinfo virtio_gpu >/dev/null 2>&1 || { echo "Missing matching cloud kernel virtio_gpu module." >&2; exit 1; }
sudo -n modprobe virtio_gpu
compgen -G '/dev/dri/card*' >/dev/null || { echo 'No real guest DRM seat.' >&2; exit 1; }
test -f /usr/share/xsessions/xfce.desktop
# This VM only: use the last-read main config and an exact seat override.
# The distro-selected account otherwise starts a password prompt for ubuntu.
# Presentation/session selection only: do not set autologin or PAM rules.
printf '%s\n' '[Seat:seat0]' 'user-session=xfce' 'greeter-session=lightdm-gtk-greeter' \
  'greeter-hide-users=true' 'greeter-show-manual-login=true' 'greeter-allow-guest=false' | \
  sudo -n tee /etc/lightdm/lightdm.conf >/dev/null
# --show-config writes its listing to stderr in this Ubuntu build. Each
# indented section is followed by source-prefixed key=value rows.
config=$(sudo -n lightdm --show-config 2>&1)
for setting in 'user-session=xfce' 'greeter-session=lightdm-gtk-greeter' \
  'greeter-hide-users=true' 'greeter-show-manual-login=true' 'greeter-allow-guest=false'; do
  awk -v wanted="$setting" '
    /^[[:space:]]*\[[^][]+\][[:space:]]*$/ {
      seat=($0 ~ /^[[:space:]]*\[Seat:seat0\][[:space:]]*$/)
      sections+=seat
      next
    }
    /^[[:space:]]*Sources:[[:space:]]*$/ { seat=0; next }
    seat && /^[[:space:]]*[[:upper:]][[:space:]]+[a-z-]+=/ {
      line=$0
      sub(/^[[:space:]]*[[:upper:]][[:space:]]+/, "", line)
      sub(/[[:space:]]+$/, "", line)
      if (substr(line, 1, index(line, "=")) == substr(wanted, 1, index(wanted, "="))) {
        rows++
        correct += (line == wanted)
      }
    }
    END { exit !(sections==1 && rows==1 && correct==1) }
  ' <<<"$config" || { echo "Missing or conflicting effective LightDM seat setting: $setting."; exit 1; }
done
APT

phase=stage-private-witness
timeout 15 "${user[@]}" 'umask 077; mkdir -p "$HOME/witness" "$HOME/.config/autostart"'
stage=("$image")
for fixture in "${fixtures[@]}"; do stage+=("$repo/scripts/$fixture"); done
if "$package"; then
  producer=ubuntu-26.04-producer.json
  "${download[@]}" --max-filesize 65536 -o "$work/$producer" \
    "https://github.com/Chibbit-99/Symul-Browser/releases/download/v0.0.2-linux-universal/$producer"
  printf '%s  %s\n' 735fee76a6db84b678e82ee3d765ab8816c026d5af4e742c902f9876c3a7b4bf \
    "$work/$producer" | sha256sum --strict --check
  stage+=("$work/$producer")
fi
timeout 60 scp -q -F "$work/ssh.conf" "${stage[@]}" symul-test@fixture:witness/
timeout 20 "${user[@]}" bash -se -- "$commit" "$digest" "$package" "$uninstall" <<'GUEST'
set -euo pipefail
umask 077
cd "$HOME/witness"
chmod 0700 Symul-Launcher-x86_64.AppImage
if [[ -r /etc/xdg/xfce4/panel/default.xml ]]; then
  dest="$HOME/.config/xfce4/xfconf/xfce-perchannel-xml"
  mkdir -p -- "$dest"
  cp -- /etc/xdg/xfce4/panel/default.xml "$dest/xfce4-panel.xml"
fi
printf '%s\n%s\n%s\n%s\n' "$1" "$2" "$3" "$4" > input
cat > "$HOME/.config/autostart/symul-seat-witness.desktop" <<'ENTRY'
[Desktop Entry]
Type=Application
Name=Disposable Symul Seat Witness
Exec=/usr/bin/python3 -BI /home/symul-test/witness/seat.py
Terminal=false
ENTRY
cat > seat.py <<'PY'
import json
import os
from pathlib import Path
import runpy
import stat
import subprocess
import time

root = Path(__file__).parent
result, error = root / "seat.json", root / "error.log"
if result.exists() or error.exists():
    raise SystemExit(0)
def require(ok, message):
    if not ok:
        raise RuntimeError(message)

try:
    commit, want, test_packages, test_removal = (root / "input").read_text().splitlines()
    aid = os.environ.get("XDG_SESSION_ID", "")
    require(aid and os.environ.get("DISPLAY", "").startswith(":") and os.environ.get("DBUS_SESSION_BUS_ADDRESS"),
            "The witness did not inherit a real local graphical session.")
    seat = dict(line.split("=", 1) for line in subprocess.check_output(
        ["loginctl", "show-session", aid, "-p", "Active", "-p", "Remote", "-p", "Class",
         "-p", "Type", "-p", "Seat", "-p", "Name", "-p", "Service", "-p", "Leader"],
        text=True, timeout=6).splitlines())
    identity = {"Active":"yes", "Remote":"no", "Class":"user", "Type":"x11",
                "Seat":"seat0", "Name":"symul-test", "Service":"lightdm"}
    require(all(seat.get(k) == v for k, v in identity.items()), f"Not the active LightDM Xorg user: {seat}")
    require(os.getuid() >= 1000 and os.geteuid() == os.getuid(), "The launcher witness must not be privileged.")
    groups = set(subprocess.check_output(["id", "-Gn"], text=True, timeout=4).split())
    require(not groups.intersection({"adm", "admin", "sudo", "root", "wheel"}), "Unexpected privileged account.")
    for exe in ("Xorg", "xfwm4", "xfce-polkit"):
        selector = [] if exe == "Xorg" else ["-u", str(os.getuid())]
        deadline = time.monotonic() + 25
        while subprocess.run(["pgrep", *selector, "-x", exe], stdout=subprocess.DEVNULL,
                             check=False).returncode != 0:
            require(time.monotonic() < deadline, f"Missing real Xorg seat prerequisite: {exe}")
            time.sleep(0.25)
    require(subprocess.run(["pgrep", "-x", "Xvfb"], stdout=subprocess.DEVNULL, check=False).returncode == 1,
            "Xvfb is not a native local Xorg session.")
    policy_paths = (Path("/sys/module/apparmor/parameters/enabled"),
                    Path("/proc/sys/kernel/apparmor_restrict_unprivileged_userns"),
                    Path("/proc/sys/kernel/unprivileged_userns_clone"))
    policy = tuple(path.read_text().strip() for path in policy_paths)
    require(policy == ("Y", "1", "1"), "Ubuntu stock policy was not observed.")
    helper = runpy.run_path(str(root / "test-native-launcher-gtk.py"))
    helper["clean_guest"]()
    packagekit = runpy.run_path(str(root / "symul-ubuntu-packagekit.py"))
    packagekit["check_available"]()  # Capability read; does not start a package transaction.
    image = root / "Symul-Launcher-x86_64.AppImage"
    require(image.resolve() == image and stat.S_IMODE(image.stat().st_mode) == 0o700
            and helper["sha256"](image) == want, "AppImage digest/mode mismatch.")
    proof = subprocess.check_output([str(image), "--launcher-fuse-proof"], stdin=subprocess.DEVNULL,
                                    text=True, timeout=20).strip()
    require(proof == "SYMUL_LAUNCHER_NATIVE_FUSE_OK", "AppImage is not ordinarily FUSE mounted.")
    # Activate no install/remove control and verify no installer/browser files appear.
    home = Path.home().resolve()
    before = helper["watched_files"](home)
    require(helper["Atspi"].init() in (0, 1), "AT-SPI was unavailable in the real desktop session.")
    helper["verify_install_choices"](image, home)
    require(helper["watched_files"](home) == before, "GTK cancellation unexpectedly created installer/browser files.")
    helper["clean_guest"]()
    require(tuple(path.read_text().strip() for path in policy_paths) == policy
            and helper["sha256"](image) == want, "Global security setting or launcher bytes changed.")
    with result.open("x", encoding="utf-8") as f:
        json.dump({"schema":1, "tested_commit":commit, "launcher_sha256":want, "seat":seat,
                   "uid":os.getuid(), "stock_apparmor_enabled":True, "native_fuse":True,
                   "native_gtk_no_stdin":True, "stable_default":True, "invalid_prerelease_refused":True,
                   "stock_packagekit_installfiles_role":True, "package_authorization_tested":False,
                   "browser_installed_or_launched":False}, f, sort_keys=True)
    if test_packages == "true":
        continuation = ["--with-uninstall"] if test_removal == "true" else []
        result = subprocess.run(["/usr/bin/python3", "-BI", str(root / "test-ubuntu-2604-graphical-packagekit.py"),
                                 str(root), want, *continuation], stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                                stderr=subprocess.STDOUT, text=True, check=False, timeout=2110 if continuation else 1310)
        require(result.returncode == 0, "Active-seat package test failed: " + result.stdout[-2000:])
except Exception as e:
    error.write_text(f"{type(e).__name__}: {e}\n", encoding="utf-8")
    raise
PY
GUEST

phase=local-pam-greeter
# Synthetic password generated in the host process, never printed, passed in argv,
# or logged. This changes only the disposable normal user's local PAM password.
secret=$(python3 -BI -c 'import secrets; print(secrets.token_hex(12))')
printf 'symul-test:%s\n' "$secret" | timeout 20 "${admin[@]}" 'sudo -n chpasswd'
if "$package"; then
  # Distinct local guest admin: stock group membership and PAM, no policy edit.
  administrator=$(python3 -BI -c 'import secrets; print(secrets.token_hex(12))')
  printf 'ubuntu:%s\n' "$administrator" | timeout 20 "${admin[@]}" 'sudo -n chpasswd'
  printf '%s' "$administrator" | timeout 12 "${user[@]}" 'umask 077; cat > "$HOME/witness/guest-admin"'
  unset administrator
  timeout 35 "${admin[@]}" bash -se <<'BUS_WITNESS'
set -euo pipefail
test "$(id -gn symul-test)" = symul-test
getent group sudo | grep -Eq '[:,]ubuntu(,|$)'
base=/run/symul-graphical-witness
sudo -n install -o root -g symul-test -m 0750 -d "$base"
sudo -n install -o root -g symul-test -m 0640 /dev/null "$base/packagekit.jsonl"
sudo -n systemd-run --quiet --unit=symul-fixture-package-observer \
  -p "StandardOutput=append:$base/packagekit.jsonl" -p "RuntimeMaxSec=45min" \
  /usr/bin/stdbuf -oL /usr/bin/busctl --system --json=short \
  "--match=interface='org.freedesktop.PackageKit.Transaction'" monitor
sudo -n systemctl is-active --quiet symul-fixture-package-observer
BUS_WITNESS
fi
timeout 30 "${admin[@]}" 'sudo -n systemctl restart lightdm'
greeter_limit=$((SECONDS + 180))
probe_greeter() {
  timeout 12 "${admin[@]}" sudo -n bash -se >"$work/greeter-probe.log" 2>&1 <<'READY'
set -euo pipefail
# Follow LightDM's actual GTK process instead of assuming X display :0 or
# relying on optional window manager metadata before a window manager exists.
packaged=/usr/sbin/lightdm-gtk-greeter
package_files=$(dpkg-query -L lightdm-gtk-greeter)
expected=$(readlink -e -- "$packaged")
grep -Fxq "$packaged" <<<"$package_files" &&
  [[ -x "$expected" && "$(stat -c %u -- "$expected")" == 0 ]] ||
  { echo 'Expected the packaged LightDM GTK executable.'; exit 1; }
# The stock lightdm-greeter-session wrapper includes this path in its
# arguments. Resolve actual executables before enforcing uniqueness.
processes=$(/usr/bin/pgrep -u lightdm -f '(^|/)lightdm-gtk-greeter( |$)') || processes=
candidates=()
while IFS= read -r pid; do
  [[ "$pid" =~ ^[0-9]+$ ]] || continue
  actual=$(readlink -e -- "/proc/$pid/exe") || continue
  [[ "$actual" != "$expected" ]] || candidates+=("$pid")
done <<<"$processes"
(( ${#candidates[@]} == 1 )) ||
  { echo "Expected exactly one packaged LightDM GTK greeter; found ${#candidates[@]}."; exit 1; }
candidate=${candidates[0]}
display= authority=
while IFS= read -r -d '' var; do
  case "$var" in
    DISPLAY=*) display=${var#DISPLAY=} ;;
    XAUTHORITY=*) authority=${var#XAUTHORITY=} ;;
  esac
done < "/proc/$candidate/environ"
[[ "$display" =~ ^:[0-9]+(\.[0-9]+)?$ && "$authority" == /* && -f "$authority" ]] ||
  { echo 'Greeter has no usable local X display/authority.'; exit 1; }
# Independently bind the X test to the active stock greeter session.
session=$(loginctl show-seat seat0 -p ActiveSession --value)
[[ "$session" =~ ^[a-zA-Z0-9]+$ ]] || { echo 'No active seat0 greeter session.'; exit 1; }
facts=$(loginctl show-session "$session" -p Active -p Remote -p Type -p Class -p Seat -p Name -p Service -p Display)
for fact in Active=yes Remote=no Type=x11 Class=greeter Seat=seat0 Name=lightdm Service=lightdm-greeter; do
  grep -Fxq "$fact" <<<"$facts" || { echo "Active seat0 greeter is missing $fact."; exit 1; }
done
reported_display=$(sed -n 's/^Display=//p' <<<"$facts")
[[ -z "$reported_display" || "$reported_display" == "${display%%.*}" ]] ||
  { echo 'The active greeter and authenticated X socket disagree.'; exit 1; }
DISPLAY="$display" XAUTHORITY="$authority" /usr/bin/python3 -BI - "$candidate" <<'XOWNER'
import ctypes as C
import sys

# Xlib Window/XID is unsigned long, native Status/Bool and pid_t are int.
Display, Window, Int, Long = C.c_void_p, C.c_ulong, C.c_int, C.c_long
P = C.POINTER


class Attributes(C.Structure):
    _fields_ = ([(k, Int) for k in ("x", "y", "width", "height", "border_width", "depth")]
                + [("visual", C.c_void_p), ("root", Window)]
                + [(k, Int) for k in ("class_", "bit_gravity", "win_gravity", "backing_store")]
                + [("backing_planes", C.c_ulong), ("backing_pixel", C.c_ulong),
                   ("save_under", Int), ("colormap", C.c_ulong), ("map_installed", Int), ("map_state", Int),
                   ("all_event_masks", Long), ("your_event_mask", Long),
                   ("do_not_propagate_mask", Long), ("override_redirect", Int), ("screen", C.c_void_p)])


class ClientSpec(C.Structure):
    _fields_ = [("client", Window), ("mask", C.c_uint)]


class ClientValue(C.Structure):
    _fields_ = [("spec", ClientSpec), ("length", Long), ("value", C.c_void_p)]


def bind(lib, name, restype, *argtypes):
    f = getattr(lib, name)
    f.restype, f.argtypes = restype, argtypes
    return f


def owned_viewable(get_focus, describe, expected):
    """Check the raw focus and its XQueryTree ancestry, not optional WM hints."""
    current = get_focus()
    if current <= 1:
        raise RuntimeError("X returned None/PointerRoot for input focus.")
    trail = []
    for _ in range(24):
        parent, root, pid, viewable, input_output = describe(current)
        trail.append((hex(current), pid, viewable))
        # Foreign focus is never accepted merely because a parent is ours.
        if len(trail) == 1 and (pid != expected or not viewable):
            raise RuntimeError(f"Raw focused X window is not owned and viewable: {trail}.")
        if pid != expected:
            raise RuntimeError(f"Focused X ancestry changed owner before a visible greeter surface: {trail}.")
        if viewable and input_output:
            return trail
        if parent == root or parent == current or parent <= 1:
            break
        current = parent
    raise RuntimeError(f"No greeter-owned visible X surface in the raw focus chain: {trail}.")


def run(expected):
    x11, xres = C.CDLL("libX11.so.6"), C.CDLL("libXRes.so.1")
    open_display = bind(x11, "XOpenDisplay", Display, C.c_char_p)
    close = bind(x11, "XCloseDisplay", Int, Display)
    focus = bind(x11, "XGetInputFocus", Int, Display, P(Window), P(Int))
    attrs = bind(x11, "XGetWindowAttributes", Int, Display, Window, P(Attributes))
    tree = bind(x11, "XQueryTree", Int, Display, Window, P(Window), P(Window), P(P(Window)), P(C.c_uint))
    free = bind(x11, "XFree", Int, C.c_void_p)
    extension = bind(xres, "XResQueryExtension", Int, Display, P(Int), P(Int))
    version = bind(xres, "XResQueryVersion", Int, Display, P(Int), P(Int))
    query = bind(xres, "XResQueryClientIds", Int, Display, Long, P(ClientSpec), P(Long), P(P(ClientValue)))
    owner = bind(xres, "XResGetClientPid", Int, P(ClientValue))
    destroy = bind(xres, "XResClientIdsDestroy", None, Long, P(ClientValue))
    connection = open_display(None)
    if not connection:
        raise RuntimeError("Could not open the local greeter X display.")
    try:
        a, b = Int(), Int()
        if not extension(connection, C.byref(a), C.byref(b)) \
                or not version(connection, C.byref(a), C.byref(b)) or (a.value, b.value) < (1, 2):
            raise RuntimeError("The X server cannot attest local X client PIDs through XRes 1.2.")

        def get_focus():
            xid, revert = Window(), Int()
            focus(connection, C.byref(xid), C.byref(revert))
            return xid.value

        def describe(xid):
            info, root, parent, count, children = Attributes(), Window(), Window(), C.c_uint(), P(Window)()
            if not attrs(connection, xid, C.byref(info)) or not tree(
                    connection, xid, C.byref(root), C.byref(parent), C.byref(children), C.byref(count)):
                raise RuntimeError(f"Focused X resource {xid:#x} disappeared.")
            if children:
                free(children)
            n, values = Long(), P(ClientValue)()
            spec = ClientSpec(xid, 2)  # XRES_CLIENT_ID_PID_MASK / LocalClientPid.
            if query(connection, 1, C.byref(spec), C.byref(n), C.byref(values)) != 0:  # X11 Success.
                raise RuntimeError(f"Cannot attest focused X resource {xid:#x}.")
            try:
                pids = {owner(C.byref(values[i])) for i in range(n.value)}
            finally:
                if values:
                    destroy(n, values)
            pid = pids.pop() if len(pids) == 1 else -1
            return parent.value, root.value, pid, info.map_state == 2, info.class_ == 1  # IsViewable, InputOutput.

        print(f"Active seat0 greeter has a viewable X focus chain: {owned_viewable(get_focus, describe, expected)}")
    finally:
        close(connection)


if __name__ == "__main__":
    try:
        run(int(sys.argv[1]))
    except RuntimeError as e:
        raise SystemExit(str(e)) from None
XOWNER
READY
}
until probe_greeter; do
  kill -0 "$vm"; [[ -S "$work/qmp" ]]
  (( SECONDS < greeter_limit )) || fail "No real focused LightDM greeter window."
  sleep 2
done
# Wait for the greeter's real LightDM PAM prompt, not an arbitrary sleep.
# The stock daemon emits counts only (not prompts, replies, or passwords).
pam_prompt_after() {
  # The track changes only when LightDM starts an anonymous or the exact named
  # authentication attempt, not when GTK redraws or an unrelated session opens.
  timeout 8 "${admin[@]}" sudo -n bash -se -- "$1" "$2" <<'PAM_STATE'
set -euo pipefail
awk -v expected="$1" -v after="$2" '
  /DEBUG: Greeter start authentication$/ { flow="anonymous"; prompt=0 }
  /DEBUG: Greeter start authentication for / {
    flow=($0 ~ /Greeter start authentication for symul-test$/) ? "symul-test" : "other"; prompt=0
  }
  /DEBUG: Prompt greeter with [1-9][0-9]* message/ { count++; prompt=count }
  END { if (flow==expected && prompt>after) print prompt; else exit 1 }
' /var/log/lightdm/lightdm.log
PAM_STATE
}
phase=local-pam-username
pam_limit=$((SECONDS + 30))
until before_prompt=$(pam_prompt_after anonymous 0) && [[ "$before_prompt" =~ ^[1-9][0-9]*$ ]]; do
  (( SECONDS < pam_limit )) || fail "LightDM did not send the greeter a username prompt."
  sleep 1
done
probe_greeter || fail "Active greeter focus changed before username input."
# QMP is private to this job, uses the real emulated virtual keyboard, and
# must not expose a network listener. No xtrace (also refused at entry).
send_greeter_field() {
python3 -BI -c '
import json,re,socket,sys,time
path,kind=sys.argv[1:]
field="symul-test" if kind=="username" else sys.stdin.readline().strip()
if kind not in ("username", "password") or (kind=="password" and not re.fullmatch("[a-f0-9]{24}",field)):
    raise SystemExit("Invalid synthetic login input.")
with socket.socket(socket.AF_UNIX,socket.SOCK_STREAM) as sock:
    sock.settimeout(8)
    sock.connect(path)
    with sock.makefile("rwb") as io:
        assert "QMP" in json.loads(io.readline())
        def execute(name,params=None):
            data={"execute":name}
            if params is not None: data["arguments"]=params
            io.write((json.dumps(data)+"\n").encode())
            io.flush()
            while True:
                line=io.readline()
                if not line: raise SystemExit("QMP closed before input was witnessed.")
                reply=json.loads(line)
                if "return" in reply: return
                if "error" in reply: raise SystemExit("QMP refused the private console input.")
        execute("qmp_capabilities")
        def key(name):
            execute("send-key",{"keys":[{"type":"qcode","data":name}],"hold-time":70})
            time.sleep(0.13)
        for letter in field:
            key("minus" if letter == "-" else letter)
        key("ret")
' "$work/qmp" "$1"
}
send_greeter_field username </dev/null
phase=local-pam-password
pam_limit=$((SECONDS + 45))
until after_prompt=$(pam_prompt_after symul-test "$before_prompt") && [[ "$after_prompt" =~ ^[1-9][0-9]*$ ]] &&
      (( after_prompt > before_prompt )); do
  (( SECONDS < pam_limit )) || fail "The manual username did not advance to a new LightDM PAM prompt."
  sleep 1
done
probe_greeter || fail "Active greeter focus changed before password input."
printf '%s\n' "$secret" | send_greeter_field password
unset secret

phase=active-xorg-and-native-gtk
limit=$((SECONDS + 210))
until timeout 8 "${user[@]}" 'test -s "$HOME/witness/seat.json"' 2>/dev/null; do
  if timeout 8 "${user[@]}" 'test -s "$HOME/witness/error.log"' 2>/dev/null; then
    fail "The graphical autostart witness reported failure."
  fi
  kill -0 "$vm"; (( SECONDS < limit )) || fail "No active local authenticated session/GTK receipt."; sleep 2
done
timeout 25 scp -q -F "$work/ssh.conf" symul-test@fixture:witness/seat.json "$work/seat.json"
if "$package"; then
  phase=real-native-packagekit-and-normal-browser
  deadline=$((SECONDS + 1340))
  if "$uninstall"; then deadline=$((SECONDS + 2140)); fi
  fenced=false
  while ! timeout 8 "${user[@]}" 'test -s "$HOME/witness/package.json"' 2>/dev/null; do
    if timeout 8 "${user[@]}" 'test -s "$HOME/witness/error.log"' 2>/dev/null; then
      fail "Active-seat package witness reported failure."
    fi
    kill -0 "$vm"; (( SECONDS < deadline )) || fail "No complete real package/browser receipt."
    if "$uninstall" && ! "$fenced" && timeout 8 "${user[@]}" 'test -f "$HOME/witness/uninstall-ready"'; then
      # A connection opened before conntrack exists can be first seen in the
      # outgoing direction. Do not introduce reply-only filtering on that very
      # connection. Enable tracking without changing packet verdicts, then use
      # an independent SSH handshake for the atomic default-deny transition.
      phase=post-install-guest-conntrack-prime
      fence_admin=(ssh -o ControlMaster=no -o ControlPath=none -F "$work/ssh.conf" ubuntu@fixture)
      fence_user=(ssh -o ControlMaster=no -o ControlPath=none -F "$work/ssh.conf" symul-test@fixture)
      timeout 15 "${fence_admin[@]}" 'sudo -n /usr/sbin/nft -f -' <<'TRACK'
add table inet symul_uninstall_witness
add counter inet symul_uninstall_witness incoming_ssh_syn
add chain inet symul_uninstall_witness track_input { type filter hook input priority 0; policy accept; }
add rule inet symul_uninstall_witness track_input ip protocol tcp tcp dport 22 tcp flags & (syn | ack) == syn ct state new ct direction original counter name incoming_ssh_syn
TRACK
      fence_counter() {
        case "$1" in incoming_ssh_syn|blocked_probe) ;; *) fail "Unexpected guest counter." ;; esac
        timeout 10 "${fence_admin[@]}" "/usr/bin/sudo -n /usr/sbin/nft -j list counter inet symul_uninstall_witness $1" |
          python3 -BI -c '
import json,sys
counters = [x["counter"] for x in json.load(sys.stdin)["nftables"] if "counter" in x]
if len(counters) != 1 or counters[0]["name"] != sys.argv[1] or not isinstance(counters[0]["packets"], int):
    raise SystemExit("Wrong guest nftables counter.")
print(counters[0]["packets"])
' "$1"
      }
      phase=post-install-guest-conntrack-fresh-ssh
      before_syn=$(fence_counter incoming_ssh_syn)
      after_syn=$(fence_counter incoming_ssh_syn)
      [[ "$before_syn" =~ ^[0-9]+$ && "$after_syn" =~ ^[0-9]+$ && "$after_syn" -gt "$before_syn" ]] ||
        fail "A fresh host-forwarded SSH connection was not tracked from its incoming SYN."
      printf 'Disposable guest conntrack observed a fresh host-forwarded SSH SYN before egress filtering.\n'

      phase=post-install-guest-egress-arm
      timeout 15 "${fence_admin[@]}" 'sudo -n /usr/sbin/nft -f -' <<'NFT'
add counter inet symul_uninstall_witness blocked_probe
add chain inet symul_uninstall_witness egress { type filter hook output priority 0; policy drop; }
add rule inet symul_uninstall_witness egress oifname "lo" accept
add rule inet symul_uninstall_witness egress ip protocol tcp tcp sport 22 ct direction reply accept
add rule inet symul_uninstall_witness egress ip daddr 10.0.2.2 udp dport 50941 counter name blocked_probe drop
NFT
      printf 'Default-deny egress returned over the tracked enabling SSH connection.\n'
      phase=post-install-guest-egress-fresh-ssh
      [[ "$(timeout 10 "${fence_user[@]}" '/usr/bin/id -un')" == symul-test ]] ||
        fail "An independent ordinary SSH session did not survive the default-deny transition."
      fence_rules() {
        timeout 10 "${fence_admin[@]}" 'sudo -n /usr/sbin/nft --stateless -n list table inet symul_uninstall_witness'
      }
      probe_fence() {
        local before after response
        before=$(fence_counter blocked_probe)
        # Fresh ordinary SSH also proves receipt transport. Probe only the built-in QEMU gateway.
        response=$(timeout 10 "${fence_user[@]}" /usr/bin/python3 -BI - <<'PROBE'
import errno
import socket

with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as probe:
    try:
        sent = probe.sendto(bytes(1), ("10.0.2.2", 50941))
    except OSError as error:
        if error.errno != errno.EPERM:
            raise
        print("NETFILTER_EPERM")
    else:
        if sent != 1:
            raise RuntimeError("Short guest UDP probe.")
        print("SENDTO_RETURNED")
PROBE
)
        after=$(fence_counter blocked_probe)
        # EPERM can be returned by the local OUTPUT hook. The exact named
        # drop counter must advance once regardless of sendto's return.
        [[ ( "$response" == NETFILTER_EPERM || "$response" == SENDTO_RETURNED ) &&
           "$before" =~ ^[0-9]+$ && "$after" =~ ^[0-9]+$ && "$after" -eq $((before + 1)) ]] ||
          fail "The ordinary VirtIO probe was not positively dropped with a fresh SSH response."
      }
      phase=post-install-guest-egress-snapshot
      fence_rules > "$work/uninstall-fence.rules"
      grep -Eq 'hook output priority (filter|0);[[:space:]]+policy drop;' "$work/uninstall-fence.rules" ||
        fail "Guest egress is not default-deny."
      phase=pre-uninstall-guest-egress-positive-drop
      probe_fence
      printf 'Guest egress probe was dropped and independent ordinary SSH still works.\n'
      phase=pre-uninstall-guest-egress-receipt
      timeout 10 "${fence_admin[@]}" 'sudo -n /usr/bin/python3 -BI -' <<'FENCE'
import hashlib, json, os
from pathlib import Path
base = Path("/run/symul-graphical-witness")
stage = base / "uninstall-fence.tmp"
body = {"schema": 1, "boot_digest": hashlib.sha256(Path("/proc/sys/kernel/random/boot_id").read_bytes()).hexdigest(),
        "probe_blocked": True, "transport": "loopback-and-host-forwarded-ssh-replies-only"}
with stage.open("x", encoding="utf-8") as out:
    os.fchmod(out.fileno(), 0o644)
    json.dump(body, out, sort_keys=True)
result = base / "uninstall-fence.json"
if result.exists() or result.is_symlink():
    raise RuntimeError("The disposable guest already has an egress receipt.")
stage.rename(result)
FENCE
      fenced=true
      phase=confirmed-native-packagekit-uninstall
    fi
    sleep 2
  done
  timeout 25 scp -q -F "$work/ssh.conf" symul-test@fixture:witness/package.json "$work/package.json"
  if "$uninstall"; then
    "$fenced" || fail "No graphically witnessed removal egress fence."
    phase=post-uninstall-guest-egress-snapshot
    fence_rules | cmp -s -- "$work/uninstall-fence.rules" - || fail "The guest egress rules changed during removal."
    phase=post-uninstall-guest-egress-positive-drop
    probe_fence
    printf 'Guest egress still drops probes after removal; independent ordinary SSH still works.\n'
  fi
fi
python3 -BI - "$work/seat.json" "$out" "$commit" "$digest" "$cloud_sha" "$accel_label" "$package" "$uninstall" <<'CHECK'
import json, pathlib, sys
src, dst, source, sha, cloud_sha, acceleration, package, uninstall = sys.argv[1:]
raw = pathlib.Path(src).read_bytes()
assert len(raw) < 4096
d = json.loads(raw)
assert d["schema"] == 1 and d["tested_commit"] == source and d["launcher_sha256"] == sha
for flag in ("stock_apparmor_enabled", "native_fuse", "native_gtk_no_stdin", "stable_default",
             "invalid_prerelease_refused", "stock_packagekit_installfiles_role"):
    assert d[flag] is True
assert d["package_authorization_tested"] is False and d["browser_installed_or_launched"] is False
d["pinned_guest_sha256"], d["vm_acceleration"] = cloud_sha, acceleration
if package == "true":
    raw = pathlib.Path(src).with_name("package.json").read_bytes()
    assert len(raw) < 32 * 1024
    r = json.loads(raw)
    assert r["schema"] == 1 and r["previous_phase"] == source and r["launcher_sha256"] == sha
    assert r["native_stock_polkit_decline_then_approve"] is True and r["native_browser_window"] is True
    assert r["retry_same_inode_receipt"] is True and 0 <= r["retry_guest_rx_bytes"] < 64 * 1024**2
    assert r["published_tag"] == "v0.0.2-linux-universal"
    assert r["package_source_commit"] == "bd242921136aff98cea286c950a6112916cb8f48"
    assert r["package_version"] == "0.0.2~test-1~ubuntu26.04"
    assert r["deb_sha256"] == "c22166560bbf3c4bce0e5ee49939fb8fec9b3fda782c661e9ff643be0ff8c49a"
    # Exact native Ubuntu 26.04 receipt from clicking the system Deny button.
    assert len(set(r["transactions"])) == 2 and r["terminal_results"][0] == [2, [48]]
    assert r["terminal_results"][1] == [1, []] and r["removal_tested"] is (uninstall == "true")
    assert isinstance(r["sandbox"], dict) and r["sandbox"]
    if uninstall == "true":
        removed = r["removal"]
        assert removed["schema"] == "symul-ubuntu-2604-graphical-uninstall/1"
        assert removed["launcher_sha256"] == sha and removed["removed_package_version"] == r["package_version"]
        assert removed["retained_synthetic_profile_sha256"] == r["profile_cookie_sha256"]
        assert removed["transaction"] not in r["transactions"] and removed["terminal_result"] == [1, []]
        assert removed["fixture_egress_witness"] == "ssh-replies-only"
        for flag in ("real_window_review_and_confirmation", "real_polkit_authorization",
                     "package_present_until_authorization", "dpkg_and_managed_entrypoints_removed",
                     "launcher_shortcut_and_cache_removed", "profile_bytes_preserved", "stock_policy_unchanged",
                     "reboot_notice_observed", "normal_launcher_exit"):
            assert removed[flag] is True
        d["disposable_guest_egress_probe_blocked_before_and_after"] = True
    else:
        assert "removal" not in r
    d["package_desktop_witness"] = r
    d["package_authorization_tested"] = True
    d["browser_installed_or_launched"] = True
with pathlib.Path(dst).open("x", encoding="utf-8") as f:
    json.dump(d, f, sort_keys=True)
    f.write("\n")
CHECK
if "$uninstall"; then
  printf 'Ubuntu 26.04 native graphical install and approved removal; profile bytes, reboot notice and fenced receipt transport verified.\n'
elif "$package"; then
  printf 'Ubuntu 26.04 native LightDM/Xorg Polkit denied/retry/approved exact package; ordinary CEF window verified. No removal tested.\n'
else
  printf 'Ubuntu 26.04 local LightDM/Xorg, ordinary AppImage/GTK and PackageKit capability witnessed. No package authorization tested.\n'
fi
