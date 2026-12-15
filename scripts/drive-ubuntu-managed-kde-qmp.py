#!/usr/bin/python3 -I
"""Drive four validated, guest-originated actions through its private QEMU input."""
import argparse
import json
import os
from pathlib import Path
import re
import socket
import stat
import subprocess
import time


ACTIVE_SEAT_CHECK = r"""set -eu
sid=$(loginctl show-seat seat0 --property=ActiveSession --value)
test -n "$sid"
data=$(loginctl show-session "$sid" --property=Active --property=Remote \
  --property=Class --property=Type --property=Seat --property=Service --property=Name)
for key in Active=yes Remote=no Class=user Type=wayland Seat=seat0 Service=sddm-autologin Name=symul-test; do
  printf '%s\n' "$data" | grep -Fxq "$key" || exit 1
done
"""

# SSH is only the control path: import no SSH environment and synthesize no
# display values. The transient user service inherits the live Plasma session.
USER_MANAGER_CHECK = r"""set -eu
runtime=/run/user/$(id -u)
test -S "$runtime/bus"
export XDG_RUNTIME_DIR="$runtime" DBUS_SESSION_BUS_ADDRESS="unix:path=$runtime/bus"
systemctl --user is-active --quiet graphical-session.target
env=$(systemctl --user show-environment)
printf '%s\n' "$env" | grep -Fxq 'XDG_SESSION_TYPE=wayland'
printf '%s\n' "$env" | grep -Eq '^XDG_CURRENT_DESKTOP=([^:]*:)*KDE(:[^:]*)*$'
printf '%s\n' "$env" | grep -Eq "^WAYLAND_DISPLAY=($runtime/)?wayland-([0-9]|[12][0-9]|3[0-2])$"
printf '%s\n' "$env" | grep -Eq '^DISPLAY=:[0-9]+([.][0-9]+)?$'
printf '%s\n' "$env" | grep -Eq '^XAUTHORITY=/.+$'
"""
START_WITNESS = USER_MANAGER_CHECK + r"""
test ! -e "$HOME/witness/started"
systemd-run --user --quiet --no-block --unit=symul-native-kde-witness \
    --property=After=graphical-session.target --property=RuntimeMaxSec=480 \
    "$HOME/witness/after-login"
"""


def key_sequence(data, sequence):
    if not isinstance(data, dict) or type(data.get("sequence")) is not int or data["sequence"] != sequence:
        raise ValueError("Unexpected action sequence.")
    if sequence in (2, 4):
        if data != {"sequence": sequence, "action": "close-active-browser-normally"}:
            raise ValueError("Unexpected close request.")
        return [["alt", "f4"]]
    path = "first" if sequence == 1 else "reopen"
    url = data.get("url")
    if (set(data) != {"sequence", "action", "url"} or data["action"] != "navigate-active-browser"
            or not isinstance(url, str)):
        raise ValueError("Unexpected navigation request.")
    target = re.fullmatch(r"http://127[.]0[.]0[.]1:([1-9][0-9]{0,4})/[a-f0-9]{24}/" + path, url)
    if not target or int(target.group(1)) > 65535:
        raise ValueError("The requested URL was not the exact synthetic loopback form.")
    special = {":": ["shift", "semicolon"], ".": ["dot"], "/": ["slash"]}
    return [["ctrl", "l"], *[special.get(ch, [ch]) for ch in url], ["ret"]]


def run_ssh(config, command):
    try:
        return subprocess.run(
            ("ssh", "-F", config, "symul-test@symul-ubuntu-managed-guest", command),
            text=True, capture_output=True, timeout=8)
    except subprocess.TimeoutExpired:
        return None


def ssh_ok(config, command):
    result = run_ssh(config, command)
    return result is not None and result.returncode == 0


WITNESS_ENDED = r"""set -eu
if test -f "$HOME/witness/failed"; then exit 0; fi
if test -f "$HOME/witness/succeeded"; then exit 1; fi
runtime=/run/user/$(id -u)
export XDG_RUNTIME_DIR="$runtime" DBUS_SESSION_BUS_ADDRESS="unix:path=$runtime/bus"
state=$(systemctl --user show --property=ActiveState --value symul-native-kde-witness.service)
case "$state" in failed|inactive) exit 0;; *) exit 1;; esac
"""


def wait_for(message, attempt, timeout, config, *, witness_running=False, interval=.4):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        ended_check = WITNESS_ENDED if witness_running else "test -f witness/failed"
        if ssh_ok(config, ended_check):
            raise RuntimeError("The guest native witness failed; inspect witness/guest-stderr.log over private SSH.")
        value = attempt()
        if value is not None:
            return value
        time.sleep(interval)
    raise RuntimeError(message)


def read_action(config, sequence):
    result = run_ssh(config, "test -f wayland-witness/next-action.json && head -c 1024 wayland-witness/next-action.json")
    if result is None or result.returncode != 0:
        return None
    data = json.loads(result.stdout)
    if isinstance(data, dict) and type(data.get("sequence")) is int and data["sequence"] == sequence - 1:
        return None
    return key_sequence(data, sequence)


def connect(qmp):
    info = qmp.lstat()
    parent = qmp.parent.lstat()
    if not (stat.S_ISSOCK(info.st_mode) and info.st_uid == os.getuid()
            and stat.S_ISDIR(parent.st_mode) and parent.st_uid == os.getuid()
            and stat.S_IMODE(parent.st_mode) == 0o700):
        raise RuntimeError("QMP must be an owned socket in the private VM directory.")
    client = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    client.settimeout(10)
    client.connect(str(qmp))
    return client


def receive(reader):
    wire = reader.readline(65537)
    if not wire or len(wire) > 65536:
        raise RuntimeError("Missing or unexpected QMP response length.")
    return json.loads(wire)


def qmp_execute(client, reader, action, data, serial):
    request = {"execute": action, "arguments": data, "id": serial}
    client.sendall(json.dumps(request).encode("ascii") + b"\r\n")
    for _ in range(32):
        response = receive(reader)
        if response.get("id") == serial:
            if "return" not in response or "error" in response:
                raise RuntimeError("The private QMP operation was rejected.")
            return
        if "event" not in response:
            raise RuntimeError("Unexpected id in private QMP response.")
    raise RuntimeError("Unexpected volume of private QMP events.")


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("qmp", type=Path)
    cli.add_argument("ssh_config")
    args = cli.parse_args()
    wait_for("No genuine active ordinary-user Plasma Wayland PAM seat.",
             lambda: True if ssh_ok(args.ssh_config, ACTIVE_SEAT_CHECK) else None,
             240, args.ssh_config)
    wait_for("The genuine Plasma user manager did not expose a complete Wayland desktop environment.",
             lambda: True if ssh_ok(args.ssh_config, USER_MANAGER_CHECK) else None,
             65, args.ssh_config)
    if not ssh_ok(args.ssh_config, ACTIVE_SEAT_CHECK) or not ssh_ok(args.ssh_config, START_WITNESS):
        raise RuntimeError("Could not start the witness in the active Plasma user manager.")
    wait_for("The Plasma user service did not enter the witness runner.",
             lambda: True if ssh_ok(args.ssh_config, "test -f witness/started") else None,
             30, args.ssh_config)
    print("Native witness started in the genuine Plasma session.", flush=True)
    # The full package digest, archive stream, installed runtime hashes and
    # producer check belong to preflight, not the interactive action timer.
    wait_for("The guest did not finish exact package and loopback preflight.",
             lambda: True if ssh_ok(args.ssh_config, "test -f wayland-witness/preflight-ready") else None,
             260, args.ssh_config, witness_running=True, interval=1.5)
    print("Guest verified package, policy, profile and loopback preflight.", flush=True)
    with connect(args.qmp) as client, client.makefile("rb") as reader:
        if "QMP" not in receive(reader):
            raise RuntimeError("Missing private QMP greeting.")
        qmp_execute(client, reader, "qmp_capabilities", {}, 0)
        serial = 0
        for sequence in range(1, 5):
            keys = wait_for(f"Guest's owned browser did not request action {sequence}.",
                            lambda: read_action(args.ssh_config, sequence), 145, args.ssh_config,
                            witness_running=True)
            if not ssh_ok(args.ssh_config, ACTIVE_SEAT_CHECK):
                raise RuntimeError("The eligible login seat changed before console input.")
            for chord in keys:
                serial += 1
                qmp_execute(client, reader, "send-key",
                            {"keys": [{"type": "qcode", "data": key} for key in chord], "hold-time": 32}, serial)
                # Each subsequent QEMU key command must wait for the preceding release, especially modifiers.
                time.sleep(0.07)
            print(f"Private QEMU console performed verified guest request {sequence}.", flush=True)
    wait_for("Guest did not produce exact success receipt after the fourth owned-window action.",
             lambda: True if ssh_ok(args.ssh_config, "test -f witness/succeeded") else None,
             75, args.ssh_config, witness_running=True)


if __name__ == "__main__":
    main()
