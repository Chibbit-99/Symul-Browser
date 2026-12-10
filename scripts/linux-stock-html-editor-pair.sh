#!/usr/bin/env bash
# Diagnostic only: run with the stock fixture compiled at this exact source.
set -euo pipefail
[[ ${GITHUB_ACTIONS:-} == true && ${RUNNER_ENVIRONMENT:-} == github-hosted ]]
[[ $# == 2 ]]
binary="$1"
libcef="$2"
here=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd)
run() {
  timeout -k 5s 105s xvfb-run -a -s '-screen 0 1280x800x24 -nolisten tcp -dpi 96' \
    python3 -IB "$here/linux-textfield-palette-fixture.py" "$binary" "$libcef" "$@"
}
for role in address search; do
  for theme in light dark; do
    control=$(run "$role" --stock-html-control "$theme") || { printf '%s\n' "$control"; exit 1; }
    printf '%s\n' "$control"
    actual=$(run "$role" --stock-html-editor "$theme") || { printf '%s\n' "$actual"; exit 1; }
    printf '%s\n' "$actual"
    control_row=$(sed -n 's/^PALETTE_HTML_MATCHED_CONTROL //p' <<< "$control")
    actual_row=$(sed -n 's/^PALETTE_HTML_PROBE_VERIFIED //p' <<< "$actual")
    [[ "$control_row" =~ ^"$role $theme "[0-9]+\ 60\ 496\ 416$ ]]
    [[ "$actual_row" == "$control_row" ]]
    printf 'Matched owned alternate/control layout for %s %s.\n' "$role" "$theme"
  done
done
