#!/usr/bin/env bash
# Run only as the write job of the owner-dispatched Debian installer workflow.
set -euo pipefail
umask 077

[[ "${GITHUB_EVENT_NAME:-}" == workflow_dispatch &&
   "${GITHUB_REPOSITORY:-}" == Chibbit-99/Symul-Browser &&
   "${GITHUB_REF:-}" == refs/heads/main &&
   "${GITHUB_ACTOR_ID:-}" =~ ^[1-9][0-9]*$ &&
   "$GITHUB_ACTOR_ID" == "${GITHUB_REPOSITORY_OWNER_ID:-}" &&
   -n "${GITHUB_REPOSITORY_OWNER:-}" &&
   "${GITHUB_TRIGGERING_ACTOR:-}" == "$GITHUB_REPOSITORY_OWNER" ]]
[[ "${GITHUB_SHA:-}" =~ ^[a-f0-9]{40}$ &&
   "${GITHUB_RUN_ID:-}" =~ ^[1-9][0-9]{0,19}$ &&
   "${GITHUB_REPOSITORY_ID:-}" =~ ^[1-9][0-9]*$ &&
   "$VERSION" =~ ^(0|[1-9][0-9]{0,8})\.(0|[1-9][0-9]{0,8})\.(0|[1-9][0-9]{0,8})$ &&
   "$ARTIFACT_ID" =~ ^[1-9][0-9]*$ &&
   "$ARTIFACT_DIGEST" =~ ^[a-f0-9]{64}$ &&
   "$ARTIFACT_NAME" =~ ^debian13-x86-64-production-candidate(-[1-9][0-9]*)?$ ]]
case "${RELEASE_MODE:-}" in
  release) prerelease=false ;;
  prerelease) prerelease=true ;;
  *) exit 2 ;;
esac
[[ "$(git rev-parse HEAD)" == "$GITHUB_SHA" && -n "$GH_TOKEN" ]]

repo="repos/$GITHUB_REPOSITORY"
tag="v$VERSION-debian13-x64"
digest="sha256:$ARTIFACT_DIGEST"
work="$RUNNER_TEMP/debian-release"
mkdir "$work"

gh api "$repo/actions/artifacts/$ARTIFACT_ID" |
  jq -e --arg id "$ARTIFACT_ID" --arg name "$ARTIFACT_NAME" --arg digest "$digest" \
    --arg run "$GITHUB_RUN_ID" --arg repo "$GITHUB_REPOSITORY_ID" --arg commit "$GITHUB_SHA" '
    (.id | tostring) == $id and .expired == false and .name == $name and .digest == $digest and
    (.workflow_run.id | tostring) == $run and
    (.workflow_run.repository_id | tostring) == $repo and
    (.workflow_run.head_repository_id | tostring) == $repo and
    .workflow_run.head_branch == "main" and .workflow_run.head_sha == $commit
  '
gh api "$repo/actions/artifacts/$ARTIFACT_ID/zip" > "$work/candidate.zip"
python3 -BI scripts/debian-candidate-receipt.py check --work "$work" \
  --artifact-zip "$work/candidate.zip" --artifact-digest "$digest" \
  --require-approved --commit "$GITHUB_SHA" --producer-run "$GITHUB_RUN_ID" --version "$VERSION"

assets="$work/candidate/assets"
grep -Fxq 'first-use-setup: only exact launcher frontend and owned desktop shortcut; no network or browser payload' "$assets/debian13-vm.log"
grep -Fxq 'first-use-launch: private PTY exact helper, synthetic transport, real stock bootstrap and restricted native renderer' "$assets/debian13-vm.log"
grep -Fxq 'first-use-reopen: actual stock GIO entry, retained cookie and selection, zero additional release fixture requests' "$assets/debian13-vm.log"
api_no_cache() {
  gh api -H 'Cache-Control: no-cache' "$@"
}
check_tag() {
  local allow_matching="$1" status
  if git ls-remote --refs --exit-code origin "refs/tags/$tag" > "$work/tag-ref"; then
    if [[ "$allow_matching" != true ]]; then
      echo "Debian tag already exists; refusing to use or move it: $tag" >&2
      return 1
    fi
    git fetch --no-tags origin "refs/tags/$tag" || return 1
    if [[ "$(git rev-parse 'FETCH_HEAD^{commit}')" != "$GITHUB_SHA" ]]; then
      echo "Debian tag does not point to the tested commit: $tag" >&2
      return 1
    fi
  else
    status=$?
    if [[ "$status" != 2 || -s "$work/tag-ref" ]]; then
      echo 'Could not prove the Debian tag is absent.' >&2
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
  -f make_latest=false -f name="Symul $VERSION for Debian 13 x86-64" \
  -f body="Debian 13 x86-64 per-user installer. Tested commit: $GITHUB_SHA. Actions run: $GITHUB_RUN_ID. SHA256SUMS lists three notice files under notices/." \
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
printf 'Published verified Debian 13 %s [%s](https://github.com/%s/releases/tag/%s) at `%s`.\n' \
  "$RELEASE_MODE" "$tag" "$GITHUB_REPOSITORY" "$tag" "$GITHUB_SHA" >> "$GITHUB_STEP_SUMMARY"
