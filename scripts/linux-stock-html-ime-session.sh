#!/usr/bin/env bash
# One owned hosted Ubuntu X11 case. This does not change system IME settings.
set -euo pipefail
umask 077
export LC_ALL=C.UTF-8
stage=preflight
private=
bus=
ime=
cleanup() {
    local code=$?
    trap - EXIT
    if (( code != 0 )); then printf 'PALETTE_IME_SETUP failed at %s (status %s)\n' "$stage" "$code" >&2; fi
    for child in "$ime" "$bus"; do
        [[ -n "$child" ]] || continue
        if jobs -pr | grep -qxF "$child"; then kill "$child" 2>/dev/null || true; fi
        wait "$child" 2>/dev/null || true
    done
    if [[ -n "$private" ]]; then rm -rf -- "$private"; fi
    exit "$code"
}
trap cleanup EXIT
trap 'exit 124' TERM INT
[[ $# == 3 && $(id -u) != 0 && ${GITHUB_ACTIONS:-} == true &&
    ${RUNNER_ENVIRONMENT:-} == github-hosted && -n ${DISPLAY:-} && -n ${XAUTHORITY:-} &&
    -n ${RUNNER_TEMP:-} && ( "$3" == address || "$3" == search ) ]]
[[ $(. /etc/os-release; printf '%s:%s' "$ID" "$VERSION_CODENAME") == ubuntu:jammy ]]
driver="$(realpath -- "$(dirname -- "$0")/linux-textfield-palette-fixture.py")"
binary="$(realpath -e -- "$1")"
cef="$(realpath -e -- "$2")"
display="$DISPLAY"
auth="$(realpath -e -- "$XAUTHORITY")"
[[ -x "$binary" && ${binary##*/} == linux_textfield_palette_fixture-* &&
    -f "$cef" && ${cef##*/} == libcef.so && -f "$auth" && ! -L "$auth" ]]
for tool in dbus-daemon gdbus ibus ibus-daemon python3; do [[ -x "/usr/bin/$tool" ]]; done
/usr/bin/python3 -IB -c 'import gi; gi.require_version("Atspi","2.0"); from gi.repository import Atspi'
# CEF appends a chromium temp directory and a SingletonSocket basename
# to its child TMPDIR; Unix pathname sockets have 107 usable bytes.
[[ ! -L /tmp && -d /tmp && $(stat -c '%u:%a' -- /tmp) == 0:1777 ]]
private="$(mktemp -d /tmp/symul-ime.XXXXXXXX)"
[[ "$private" == "$(realpath -- "$private")" && "$private" =~ ^/tmp/symul-ime\.[A-Za-z0-9]{8}$ &&
    $(stat -c '%u:%a' -- "$private") == "$(id -u):700" ]]
mkdir -m 700 -- "$private"/{home,tmp,config,data,cache,ime-run}
export RUNNER_TEMP="$private" HOME="$private/home"
export XDG_CONFIG_HOME="$private/config" XDG_DATA_HOME="$private/data"
export XDG_CACHE_HOME="$private/cache" XDG_RUNTIME_DIR="$private/ime-run" TMPDIR="$private/tmp"
export DBUS_SESSION_BUS_ADDRESS="unix:path=$XDG_RUNTIME_DIR/session.sock"
export IBUS_ADDRESS="unix:path=$XDG_RUNTIME_DIR/ibus.sock"
export GTK_IM_MODULE=ibus XMODIFIERS=@im=ibus
private_env=(
    PATH=/usr/bin:/bin LC_ALL=C.UTF-8 GITHUB_ACTIONS=true RUNNER_ENVIRONMENT=github-hosted
    DISPLAY="$display" XAUTHORITY="$auth" RUNNER_TEMP="$RUNNER_TEMP" HOME="$HOME"
    XDG_CONFIG_HOME="$XDG_CONFIG_HOME" XDG_DATA_HOME="$XDG_DATA_HOME" XDG_CACHE_HOME="$XDG_CACHE_HOME"
    XDG_RUNTIME_DIR="$XDG_RUNTIME_DIR" TMPDIR="$TMPDIR"
    DBUS_SESSION_BUS_ADDRESS="$DBUS_SESSION_BUS_ADDRESS" IBUS_ADDRESS="$IBUS_ADDRESS"
    GTK_IM_MODULE=ibus XMODIFIERS=@im=ibus SYMUL_FIXTURE_IME=1
)
exec_private() { /usr/bin/env -i "${private_env[@]}" "$@"; }
wait_socket() {
    for ((i=0; i<100; i++)); do
        [[ -S "$1" ]] && return
        kill -0 "$2"
        sleep .05
    done
    return 1
}
stage=private-session-bus
/usr/bin/env -i "${private_env[@]}" /usr/bin/dbus-daemon --session --nofork --nopidfile \
    --address="$DBUS_SESSION_BUS_ADDRESS" >"$private/bus.log" 2>&1 &
bus=$!
wait_socket "$XDG_RUNTIME_DIR/session.sock" "$bus"
stage=private-ibus-engine
/usr/bin/env -i "${private_env[@]}" /usr/bin/ibus-daemon --single --xim --cache=none --address="$IBUS_ADDRESS" \
    >"$private/ibus.log" 2>&1 &
ime=$!
wait_socket "$XDG_RUNTIME_DIR/ibus.sock" "$ime"
[[ "$(exec_private /usr/bin/timeout 8s /usr/bin/ibus list-engine | grep -c 'xkb:us::eng')" == 1 ]]
exec_private /usr/bin/timeout 8s /usr/bin/ibus engine xkb:us::eng
[[ "$(exec_private /usr/bin/timeout 8s /usr/bin/ibus engine)" == xkb:us::eng ]]
stage=private-atspi-service
exec_private /usr/bin/timeout 8s /usr/bin/gdbus call --session --dest org.a11y.Bus \
    --object-path /org/a11y/bus --method org.a11y.Bus.GetAddress | grep -q 'unix:'
printf 'PALETTE_IME_SETUP private X11, IBus xkb:us::eng and AT-SPI ready\n'
stage=owned-native-fixture
exec_private /usr/bin/timeout -k 8s 100s /usr/bin/python3 -IB "$driver" \
    "$binary" "$cef" "$3" --stock-html-editor dark
[[ "$(exec_private /usr/bin/timeout 8s /usr/bin/ibus engine)" == xkb:us::eng ]]
stage=complete
