#!/usr/bin/env bash
# Run one complete shard with its own runner and one Xvfb instance per fixture.
set -euo pipefail
[[ "$#" == 3 && "$1" =~ ^[1-8]$ && -d "$2" && "${ARCHIVE_SHA256:-}" =~ ^[a-f0-9]{64}$ ]]
shard=$1
payload=$2
receipt=$3
expected=(0 1 7 9 10 10 10 10 10)
completed=0
[[ "$(git rev-parse HEAD)" == "$GITHUB_SHA" && "$(< "$payload/commit")" == "$GITHUB_SHA" ]]
install -D -m 0755 "$payload/symul" "$PWD/target/debug/symul"
history_test="$payload/linux-history-fixture"
split_test="$payload/linux-split-geometry-fixture"
offline_test="$payload/linux-offline-save-fixture"
private_test="$payload/linux-private-context-fixture"
context_cancel_test="$payload/linux-context-cancel-fixture"
lifetime_test="$payload/linux-window-lifetime-fixture"
fullscreen_test="$payload/linux-window-fullscreen-fixture"
page_info_version="$(< "$payload/version")"
[[ -n "$page_info_version" ]]
for executable in "$history_test" "$split_test" "$offline_test" "$private_test" "$context_cancel_test" "$lifetime_test" "$fullscreen_test"; do
  [[ -x "$executable" ]]
done

mapfile -t libraries < <(find "$CEF_PATH" -type f -name libcef.so -print)
if [[ "${#libraries[@]}" != 1 ]]; then
  printf 'Expected one CEF runtime, found %s.\n' "${#libraries[@]}" >&2
  exit 1
fi
runtime="$(dirname "${libraries[0]}")"
test -r "$runtime/resources.pak"
test -d "$runtime/locales"
export SYMUL_CEF_RESOURCES="$runtime"
export LD_LIBRARY_PATH="$runtime${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"

run_native_fixture() {
  local fixture=$1 status=0
  shift
  printf 'Native fixture: %s\n' "$fixture" || :
  if [[ "$fixture" == "scripts/linux-page-tab-cycle-fixture.sh" ]]; then
    timeout -k 10s 300s xvfb-run "$@" || status=$?
    if (( status == 124 || status == 137 )); then
      printf 'Tab-cycle fixture timed out or was killed (exit %d).\n' "$status" >&2
    fi
  else
    xvfb-run "$@" || status=$?
  fi
  if (( status != 0 )); then
    printf 'Native fixture failed: %s (exit %d)\n' "$fixture" "$status" >&2 || :
  fi
  if (( status == 0 )); then
    completed=$((completed + 1))
  fi
  return "$status"
}

# Keep the groups approximately balanced from the timing of actual browser runs.
case "$shard" in
  1)
    run_native_fixture 'scripts/linux-smoke.sh' -a -s "-screen 0 1024x768x24 -nolisten tcp" bash scripts/linux-smoke.sh "$PWD/target/debug/symul" "${libraries[0]}"
    ;;
  2)
    run_native_fixture 'scripts/linux-extensions-viewport-fixture.py' -a -s "-screen 0 1280x800x24 -nolisten tcp -dpi 96" python3 -IB scripts/linux-extensions-viewport-fixture.py "$PWD/target/debug/symul" "${libraries[0]}" 132 59
    run_native_fixture 'scripts/linux-concept-menu-glyph-fixture.py' -a -s "-screen 0 1024x768x24 -nolisten tcp -dpi 96" python3 -IB scripts/linux-concept-menu-glyph-fixture.py "$PWD/target/debug/symul" "${libraries[0]}"
    run_native_fixture 'scripts/linux-tab-pin-fixture.sh' -a -s "-screen 0 2304x900x24 -nolisten tcp -dpi 96" bash scripts/linux-tab-pin-fixture.sh "$PWD/target/debug/symul" "${libraries[0]}"
    run_native_fixture 'scripts/linux-f6-address-fixture.sh' -a -s "-screen 0 1024x768x24 -nolisten tcp -dpi 96" bash scripts/linux-f6-address-fixture.sh "$PWD/target/debug/symul" "${libraries[0]}"
    run_native_fixture 'scripts/linux-last-tab-shortcut-fixture.sh' -a -s "-screen 0 1024x768x24 -nolisten tcp -dpi 96" bash scripts/linux-last-tab-shortcut-fixture.sh "$PWD/target/debug/symul" "${libraries[0]}"
    run_native_fixture 'scripts/linux-page-tab-cycle-fixture.sh' -a -s "-screen 0 1024x768x24 -nolisten tcp -dpi 96" bash scripts/linux-page-tab-cycle-fixture.sh "$PWD/target/debug/symul" "${libraries[0]}"
    run_native_fixture 'scripts/linux-bookmark-preview-fixture.sh (--paging)' -a -s "-screen 0 1280x800x24 -nolisten tcp -dpi 96" bash scripts/linux-bookmark-preview-fixture.sh "$PWD/target/debug/symul" "${libraries[0]}" --paging
    ;;
  3)
    run_native_fixture 'scripts/linux-tab-pin-fixture.sh (--stale-sibling)' -a -s "-screen 0 2304x900x24 -nolisten tcp -dpi 96" bash scripts/linux-tab-pin-fixture.sh "$PWD/target/debug/symul" "${libraries[0]}" --stale-sibling
    run_native_fixture 'scripts/linux-context-cancel-fixture.sh' -a -s "-screen 0 1280x800x24 -nolisten tcp" bash scripts/linux-context-cancel-fixture.sh "$context_cancel_test" "${libraries[0]}"
    run_native_fixture 'scripts/linux-page-info-fixture.py' -a -s "-screen 0 1280x800x24 -nolisten tcp -dpi 96" python3 -IB scripts/linux-page-info-fixture.py "$PWD/target/debug/symul" "${libraries[0]}" "$page_info_version"
    run_native_fixture 'scripts/linux-manual-home-fixture.sh' -a -s "-screen 0 1024x768x24 -nolisten tcp" bash scripts/linux-manual-home-fixture.sh "$PWD/target/debug/symul" "${libraries[0]}"
    run_native_fixture 'scripts/linux-address-new-tab-fixture.sh' -a -s "-screen 0 1024x768x24 -nolisten tcp -dpi 96" bash scripts/linux-address-new-tab-fixture.sh "$PWD/target/debug/symul" "${libraries[0]}"
    run_native_fixture 'scripts/linux-reload-post-baseline.sh' -a -s "-screen 0 1024x768x24 -nolisten tcp -dpi 96" bash scripts/linux-reload-post-baseline.sh "$PWD/target/debug/symul" "${libraries[0]}"
    run_native_fixture 'scripts/linux-address-calculator-fixture.sh' -a -s "-screen 0 1024x768x24 -nolisten tcp -dpi 96" bash scripts/linux-address-calculator-fixture.sh "$PWD/target/debug/symul" "${libraries[0]}"
    run_native_fixture 'scripts/linux-focus-timer-fixture.sh' -a -s "-screen 0 1024x768x24 -nolisten tcp -dpi 96" bash scripts/linux-focus-timer-fixture.sh "$PWD/target/debug/symul" "${libraries[0]}"
    run_native_fixture 'scripts/linux-menu-open-page-copy-fixture.sh' -a -s "-screen 0 1024x768x24 -nolisten tcp -dpi 96" bash scripts/linux-menu-open-page-copy-fixture.sh "$PWD/target/debug/symul" "${libraries[0]}"
    ;;
  4)
    run_native_fixture 'scripts/linux-concept-native-chrome-fixture.sh' -a -s "-screen 0 1440x900x24 -nolisten tcp -dpi 96" bash scripts/linux-concept-native-chrome-fixture.sh "$PWD/target/debug/symul" "${libraries[0]}"
    run_native_fixture 'scripts/linux-concept-native-chrome-fixture.sh (--minimum-six-behavior)' -a -s "-screen 0 1280x800x24 -nolisten tcp -dpi 96" bash scripts/linux-concept-native-chrome-fixture.sh "$PWD/target/debug/symul" "${libraries[0]}" --minimum-six-behavior
    run_native_fixture 'scripts/linux-split-pointer-revocation-fixture.sh' -a -s "-screen 0 1280x768x24 -nolisten tcp" bash scripts/linux-split-pointer-revocation-fixture.sh "$split_test" "${libraries[0]}"
    run_native_fixture 'scripts/linux-private-context-fixture.sh' -a -s "-screen 0 1024x768x24 -nolisten tcp" bash scripts/linux-private-context-fixture.sh "$private_test" "${libraries[0]}"
    run_native_fixture 'scripts/linux-picker-new-tab-fixture.sh' -a -s "-screen 0 1024x768x24 -nolisten tcp" bash scripts/linux-picker-new-tab-fixture.sh "$PWD/target/debug/symul" "${libraries[0]}"
    run_native_fixture 'scripts/linux-window-fullscreen-fixture.sh' -a -s "-screen 0 1024x768x24 -nolisten tcp -dpi 96" bash scripts/linux-window-fullscreen-fixture.sh "$fullscreen_test" "${libraries[0]}"
    run_native_fixture 'scripts/linux-picker-same-title-host-fixture.sh' -a -s "-screen 0 1024x768x24 -nolisten tcp -dpi 96" bash scripts/linux-picker-same-title-host-fixture.sh "$PWD/target/debug/symul" "${libraries[0]}"
    run_native_fixture 'scripts/linux-history-clear-filter-fixture.sh' -a -s "-screen 0 1024x768x24 -nolisten tcp -dpi 96" bash scripts/linux-history-clear-filter-fixture.sh "$PWD/target/debug/symul" "${libraries[0]}"
    run_native_fixture 'scripts/linux-menu-recent-fixture.sh' -a -s "-screen 0 1024x768x24 -nolisten tcp -dpi 96" bash scripts/linux-menu-recent-fixture.sh "$PWD/target/debug/symul" "${libraries[0]}"
    run_native_fixture 'scripts/linux-work-tab-set-fixture.sh' -a -s "-screen 0 1024x768x24 -nolisten tcp -dpi 96" bash scripts/linux-work-tab-set-fixture.sh "$PWD/target/debug/symul" "${libraries[0]}"
    ;;
  5)
    run_native_fixture 'scripts/linux-concept-rail-fixture.py' -a -s "-screen 0 1024x768x24 -nolisten tcp -dpi 96" python3 -IB scripts/linux-concept-rail-fixture.py "$PWD/target/debug/symul" "${libraries[0]}"
    run_native_fixture 'scripts/linux-image-rule-baseline.sh' -a -s "-screen 0 1024x768x24 -nolisten tcp" bash scripts/linux-image-rule-baseline.sh "$PWD/target/debug/symul" "${libraries[0]}"
    run_native_fixture 'scripts/linux-split-pointer-recovery-fixture.sh' -a -s "-screen 0 1280x768x24 -nolisten tcp" bash scripts/linux-split-pointer-recovery-fixture.sh "$split_test" "${libraries[0]}"
    run_native_fixture 'scripts/linux-offline-save-fixture.sh' -a -s "-screen 0 1024x768x24 -nolisten tcp" bash scripts/linux-offline-save-fixture.sh "$offline_test" "${libraries[0]}" "$PWD/target/debug/symul"
    run_native_fixture 'scripts/linux-about-fixture.sh' -a -s "-screen 0 1024x768x24 -nolisten tcp" bash scripts/linux-about-fixture.sh "$PWD/target/debug/symul" "${libraries[0]}"
    run_native_fixture 'scripts/linux-new-tab-placement-fixture.py' -a -s "-screen 0 1280x800x24 -nolisten tcp -dpi 96" python3 -IB scripts/linux-new-tab-placement-fixture.py "$PWD/target/debug/symul" "${libraries[0]}"
    run_native_fixture 'scripts/linux-alt-d-address-smoke.sh' -a -s "-screen 0 1024x768x24 -nolisten tcp -dpi 96" bash scripts/linux-alt-d-address-smoke.sh "$PWD/target/debug/symul" "${libraries[0]}"
    run_native_fixture 'scripts/linux-session-link-chooser-fixture.sh' -a -s "-screen 0 1024x768x24 -nolisten tcp -dpi 96" bash scripts/linux-session-link-chooser-fixture.sh "$PWD/target/debug/symul" "${libraries[0]}"
    run_native_fixture 'scripts/linux-page-close-window-fixture.sh' -a -s "-screen 0 1024x768x24 -nolisten tcp -dpi 96" bash scripts/linux-page-close-window-fixture.sh "$PWD/target/debug/symul" "${libraries[0]}"
    run_native_fixture 'scripts/linux-page-new-window-fixture.sh' -a -s "-screen 0 1024x768x24 -nolisten tcp -dpi 96" bash scripts/linux-page-new-window-fixture.sh "$PWD/target/debug/symul" "${libraries[0]}"
    ;;
  6)
    run_native_fixture 'scripts/linux-history-fixture.sh' -a -s "-screen 0 1024x768x24 -nolisten tcp" bash scripts/linux-history-fixture.sh "$history_test" "${libraries[0]}"
    run_native_fixture 'scripts/linux-split-geometry-fixture.sh' -a -s "-screen 0 1280x768x24 -nolisten tcp" bash scripts/linux-split-geometry-fixture.sh "$split_test" "${libraries[0]}"
    run_native_fixture 'scripts/linux-menu-shortcuts-fixture.py' -a -s "-screen 0 1280x800x24 -nolisten tcp -dpi 96" python3 -IB scripts/linux-menu-shortcuts-fixture.py "$PWD/target/debug/symul" "${libraries[0]}"
    run_native_fixture 'scripts/linux-omnibox-surface-fixture.py' -a -s "-screen 0 1024x768x24 -nolisten tcp -dpi 96" python3 -IB scripts/linux-omnibox-surface-fixture.py "$PWD/target/debug/symul" "${libraries[0]}"
    run_native_fixture 'scripts/linux-address-live-palette-fixture.py' -a -s "-screen 0 1440x900x24 -nolisten tcp -dpi 96" python3 -IB scripts/linux-address-live-palette-fixture.py "$PWD/target/debug/symul" "${libraries[0]}"
    run_native_fixture 'scripts/linux-session-link-name-fixture.sh' -a -s "-screen 0 1024x768x24 -nolisten tcp -dpi 96" bash scripts/linux-session-link-name-fixture.sh "$PWD/target/debug/symul" "${libraries[0]}"
    run_native_fixture 'scripts/linux-history-site-groups-fixture.sh' -a -s "-screen 0 1024x768x24 -nolisten tcp -dpi 96" bash scripts/linux-history-site-groups-fixture.sh "$PWD/target/debug/symul" "${libraries[0]}"
    run_native_fixture 'scripts/linux-find-replace-query-fixture.sh' -a -s "-screen 0 1024x768x24 -nolisten tcp -dpi 96" bash scripts/linux-find-replace-query-fixture.sh "$PWD/target/debug/symul" "${libraries[0]}"
    run_native_fixture 'scripts/linux-first-bookmark-save-fixture.sh (--held-confirm)' -a -s "-screen 0 1024x768x24 -nolisten tcp -dpi 96" bash scripts/linux-first-bookmark-save-fixture.sh "$PWD/target/debug/symul" "${libraries[0]}" --held-confirm
    run_native_fixture 'scripts/linux-open-tab-suggestions-preference-fixture.sh' -a -s "-screen 0 1024x768x24 -nolisten tcp -dpi 96" bash scripts/linux-open-tab-suggestions-preference-fixture.sh "$PWD/target/debug/symul" "${libraries[0]}"
    ;;
  7)
    run_native_fixture 'scripts/linux-picker-background-audio-fixture.py' -a -s "-screen 0 1280x800x24 -nolisten tcp -dpi 96" python3 -IB scripts/linux-picker-background-audio-fixture.py "$PWD/target/debug/symul" "${libraries[0]}"
    run_native_fixture 'scripts/linux-toolbar-glyphs-fixture.py' -a -s "-screen 0 1024x768x24 -nolisten tcp -dpi 96" python3 -IB scripts/linux-toolbar-glyphs-fixture.py "$PWD/target/debug/symul" "${libraries[0]}"
    run_native_fixture 'scripts/linux-concept-native-chrome-fixture.sh (--long-title-tooltip)' -a -s "-screen 0 1440x900x24 -nolisten tcp -dpi 96" bash scripts/linux-concept-native-chrome-fixture.sh "$PWD/target/debug/symul" "${libraries[0]}" --long-title-tooltip
    run_native_fixture 'scripts/linux-window-lifetime-fixture.sh' -a -s "-screen 0 2304x900x24 -nolisten tcp" bash scripts/linux-window-lifetime-fixture.sh "$lifetime_test" "${libraries[0]}"
    run_native_fixture 'scripts/linux-picker-endpoints-fixture.py' -a -s "-screen 0 1024x768x24 -nolisten tcp -dpi 96" python3 -IB scripts/linux-picker-endpoints-fixture.py "$PWD/target/debug/symul" "${libraries[0]}"
    run_native_fixture 'scripts/linux-toolbar-about-fixture.py' -a -s "-screen 0 1280x800x24 -nolisten tcp -dpi 96" python3 -IB scripts/linux-toolbar-about-fixture.py "$PWD/target/debug/symul" "${libraries[0]}"
    run_native_fixture 'scripts/linux-session-folder-rename-fixture.sh' -a -s "-screen 0 1024x768x24 -nolisten tcp -dpi 96" bash scripts/linux-session-folder-rename-fixture.sh "$PWD/target/debug/symul" "${libraries[0]}"
    run_native_fixture 'scripts/linux-picker-mute-markers-fixture.sh' -a -s "-screen 0 1024x768x24 -nolisten tcp -dpi 96" bash scripts/linux-picker-mute-markers-fixture.sh "$PWD/target/debug/symul" "${libraries[0]}"
    run_native_fixture 'scripts/linux-find-case-control-fixture.sh' -a -s "-screen 0 1024x768x24 -nolisten tcp -dpi 96" bash scripts/linux-find-case-control-fixture.sh "$PWD/target/debug/symul" "${libraries[0]}"
    run_native_fixture 'scripts/linux-history-filter-paging-fixture.sh' -a -s "-screen 0 1024x768x24 -nolisten tcp -dpi 96" bash scripts/linux-history-filter-paging-fixture.sh "$PWD/target/debug/symul" "${libraries[0]}"
    ;;
  8)
    run_native_fixture 'scripts/linux-bookmark-preview-fixture.sh (--toolbar)' -a -s "-screen 0 1024x768x24 -nolisten tcp -dpi 96" bash scripts/linux-bookmark-preview-fixture.sh "$PWD/target/debug/symul" "${libraries[0]}" --toolbar
    run_native_fixture 'scripts/linux-downloads-panel-fixture.py' -a -s "-screen 0 1440x900x24 -nolisten tcp -dpi 96" python3 -IB scripts/linux-downloads-panel-fixture.py "$PWD/target/debug/symul" "${libraries[0]}" 96 59
    run_native_fixture 'scripts/linux-home-settings-fixture.sh' -a -s "-screen 0 1440x900x24 -nolisten tcp -dpi 96" bash scripts/linux-home-settings-fixture.sh "$PWD/target/debug/symul" "${libraries[0]}"
    run_native_fixture 'scripts/linux-new-tab-page-fixture.sh' -a -s "-screen 0 1440x900x24 -nolisten tcp -dpi 96" bash scripts/linux-new-tab-page-fixture.sh "$PWD/target/debug/symul" "${libraries[0]}"
    run_native_fixture 'scripts/linux-suggestion-dismissal.sh' -a -s "-screen 0 1024x768x24 -nolisten tcp" bash scripts/linux-suggestion-dismissal.sh "$PWD/target/debug/symul" "${libraries[0]}"
    run_native_fixture 'scripts/linux-split-geometry-fixture.sh (pointer)' -a -s "-screen 0 1280x768x24 -nolisten tcp" bash scripts/linux-split-geometry-fixture.sh "$split_test" "${libraries[0]}" pointer
    run_native_fixture 'scripts/linux-new-window-product-fixture.sh' -a -s "-screen 0 1024x768x24 -nolisten tcp" bash scripts/linux-new-window-product-fixture.sh "$PWD/target/debug/symul" "${libraries[0]}"
    run_native_fixture 'scripts/linux-reload-keys-smoke.sh' -a -s "-screen 0 1024x768x24 -nolisten tcp -dpi 96" bash scripts/linux-reload-keys-smoke.sh "$PWD/target/debug/symul" "${libraries[0]}"
    run_native_fixture 'scripts/linux-menu-page-mute-fixture.sh' -a -s "-screen 0 1024x768x24 -nolisten tcp -dpi 96" bash scripts/linux-menu-page-mute-fixture.sh "$PWD/target/debug/symul" "${libraries[0]}"
    run_native_fixture 'scripts/linux-menu-tab-order-fixture.sh' -a -s "-screen 0 1024x768x24 -nolisten tcp -dpi 96" bash scripts/linux-menu-tab-order-fixture.sh "$PWD/target/debug/symul" "${libraries[0]}"
    ;;
esac
[[ "$completed" == "${expected[$shard]}" ]]
printf '%s\n' "$GITHUB_SHA" "$ARCHIVE_SHA256" "$shard" "$completed" > "$receipt"
