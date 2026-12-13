#!/usr/bin/env bash
# Write job only; no run here may publish without the repository owner's manual dispatch.
set -euo pipefail
umask 077
case "${RELEASE_MODE:-}" in
  release) prerelease=false ;;
  prerelease) prerelease=true ;;
  *) exit 2 ;;
esac
bash scripts/prepare-linux-universal-assets.sh
repo="repos/$GITHUB_REPOSITORY"
tag="v$VERSION-linux-universal"
work="$RUNNER_TEMP/linux-universal-release"
assets="$work/candidate/assets"
[[ -f "$assets/linux-universal.json" && ! -L "$assets/linux-universal.json" ]]
launcher_name=Symul-Launcher-x86_64.AppImage
read -r launcher_hash _ < <(sha256sum -- "$assets/$launcher_name")
[[ "$launcher_hash" =~ ^[a-f0-9]{64}$ ]]
launcher_url="https://github.com/$GITHUB_REPOSITORY/releases/download/$tag/$launcher_name"
read -r -d '' launcher_install <<'COMMAND' || :
bash -c 'set -euo pipefail; umask 077; d=$(mktemp -d); trap "rm -rf -- \"\$d\"" EXIT; app="$d/Symul-Launcher-x86_64.AppImage"; curl -fsSL --proto "=https" --proto-redir "=https" -o "$app" "$1"; printf "%s  %s\n" "$2" "$app" | sha256sum --strict --check; chmod 700 "$app"; "$app" --install-launcher' install-symul
COMMAND
launcher_install=$(printf '%s %q %q' "$launcher_install" "$launcher_url" "$launcher_hash")
release_notes=$(cat <<NOTES
Supported builds in this release: Debian 13 x86-64, Ubuntu 24.04 x86-64, and Ubuntu 26.04 x86-64.

Install only the launcher and its Applications shortcut with this one Bash command (normal user; requires curl, Python 3.11+, a desktop terminal, and working AppImage/FUSE support):

\`\`\`bash
$launcher_install
\`\`\`

Setup can remove group-write permission from your own standard launcher folders if they use a private group. It does not change shared folders, symlinks, custom access rules, or system settings.

Then open Symul Launcher from Applications. The launcher contains no browser engine; select the release channel and it picks the tested package for your operating system. Ubuntu's managed package asks for installation approval once; browser launch remains unprivileged.

Ubuntu packages are for fresh installation only. In-place upgrades are not supported. Prerelease builds are intended for testing, preferably with a disposable profile or VM.

Tested commit: $GITHUB_SHA. Actions run: $GITHUB_RUN_ID.
The Linux manifest lists every verified asset and its SHA-256; SHA256SUMS is specific to the Debian bundle.
NOTES
)
api_no_cache() {
  gh api -H 'Cache-Control: no-cache' "$@"
}
check_tag() {
  local allow_matching="$1" status
  if git ls-remote --refs --exit-code origin "refs/tags/$tag" > "$work/tag-ref"; then
    if [[ "$allow_matching" != true ]]; then
      echo "Linux release tag already exists; refusing to use or move it: $tag" >&2
      return 1
    fi
    git fetch --no-tags origin "refs/tags/$tag" || return 1
    if [[ "$(git rev-parse 'FETCH_HEAD^{commit}')" != "$GITHUB_SHA" ]]; then
      echo "Linux release tag does not point to the tested commit: $tag" >&2
      return 1
    fi
  else
    status=$?
    if [[ "$status" != 2 || -s "$work/tag-ref" ]]; then
      echo 'Could not prove the Linux release tag is absent.' >&2
      return 1
    fi
  fi
}
check_release_index() {
  local expected_id="$1"
  api_no_cache --paginate "$repo/releases?per_page=100" |
    jq -es --arg tag "$tag" --arg id "$expected_id" '
      if length >= 1 and all(.[]; type == "array") then . else error("Missing or invalid GitHub releases page") end |
      if all(.[][]; type == "object" and (.tag_name | type) == "string" and (.id | type) == "number") then . else error("Malformed GitHub release record") end |
      [.[][] | select(.tag_name == $tag)] |
      if $id == "" then length == 0 else
        length == 1 and (.[0].id | tostring) == $id
      end
    '
}
check_release_header() {
  local expected_draft="$1" response="$2"
  jq -e --arg tag "$tag" --arg commit "$GITHUB_SHA" --arg id "$draft_id" \
    --argjson pre "$prerelease" --argjson draft "$expected_draft" '
      (.id | tostring) == $id and .tag_name == $tag and .target_commitish == $commit and
      .prerelease == $pre and .draft == $draft and
      has("published_at") and
      (if $draft then .published_at == null else (.published_at | type) == "string" end)
    ' "$response"
}
check_assets() {
  api_no_cache --paginate "$repo/releases/$draft_id/assets?per_page=100" |
    jq -es 'add' > "$work/remote-assets.json"
  python3 -BI - "$assets" "$work/remote-assets.json" <<'PY'
import hashlib
import json
from pathlib import Path
import sys

local = {}
for path in Path(sys.argv[1]).rglob("*"):
    if path.is_file():
        if path.name in local:
            raise SystemExit("Non-unique flat asset name")
        with path.open("rb") as stream:
            local[path.name] = (path.stat().st_size,
                                "sha256:" + hashlib.file_digest(stream, "sha256").hexdigest())
entries = json.loads(Path(sys.argv[2]).read_text())
remote = {asset["name"]: (asset["size"], asset["digest"]) for asset in entries}
if not local or len(entries) != len(remote) or any(a["state"] != "uploaded" for a in entries) or remote != local:
    raise SystemExit("Remote release assets do not match the verified names, sizes and digests")
PY
}

check_tag false
check_release_index ""
# Explicit target_commitish is essential: if tag_name does not exist, the API otherwise targets
# the current default branch, not the dispatch SHA. Do not separate this into a tag-push operation.
gh api --method POST "$repo/releases" \
  -f tag_name="$tag" -f target_commitish="$GITHUB_SHA" -F draft=true -F prerelease="$prerelease" \
  -f make_latest=false -f name="Symul $VERSION for Linux x86-64" \
  -f body="$release_notes" \
  > "$work/created.json"
draft_id=$(jq -er '.id | tostring | select(test("^[1-9][0-9]*$"))' "$work/created.json")
check_release_header true "$work/created.json"
check_tag true

# Use the exact new release ID, not gh release upload's tag-based lookup.
find "$assets" -type f -print0 > "$work/upload-paths"
while IFS= read -r -d '' path; do
  name="${path##*/}"
  [[ "$name" =~ ^[A-Za-z0-9._-]+$ ]]
  curl --disable --fail-with-body --silent --show-error --proto '=https' \
    --request POST --header "Authorization: Bearer $GH_TOKEN" \
    --header 'Content-Type: application/octet-stream' --data-binary "@$path" \
    --output /dev/null "https://uploads.github.com/$repo/releases/$draft_id/assets?name=$name"
done < "$work/upload-paths"

check_assets
check_release_index "$draft_id"
check_tag true
api_no_cache "$repo/releases/$draft_id" > "$work/pre-publish.json"
check_release_header true "$work/pre-publish.json"

# Only this request publishes. Do not retry automatically; an uncertain response requires
# checking this ID in GitHub, not creating a second draft, tag, or release.
gh api --method PATCH "$repo/releases/$draft_id" \
  -f tag_name="$tag" -f target_commitish="$GITHUB_SHA" -F prerelease="$prerelease" \
  -f make_latest=false -F draft=false > "$work/published.json"
check_release_header false "$work/published.json"
git fetch --no-tags origin "refs/tags/$tag"
[[ "$(git rev-parse 'FETCH_HEAD^{commit}')" == "$GITHUB_SHA" ]]
api_no_cache "$repo/releases/$draft_id" > "$work/confirmed.json"
check_release_header false "$work/confirmed.json"
check_release_index "$draft_id"
check_assets
printf 'Published verified Linux %s [%s](https://github.com/%s/releases/tag/%s) at `%s`.\n' \
  "$RELEASE_MODE" "$tag" "$GITHUB_REPOSITORY" "$tag" "$GITHUB_SHA" >> "$GITHUB_STEP_SUMMARY"
