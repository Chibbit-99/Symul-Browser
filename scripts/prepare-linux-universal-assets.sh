#!/usr/bin/env bash
# Read-only verification: validate artifacts for this one owner-dispatched run.
set -euo pipefail
umask 077

# The publisher invokes this script with no arguments. Keep its original
# owner-dispatch guard distinct from the forced-Test, read-only main-push path.
case "$#:${1:-}" in
  0:)
    [[ "${GITHUB_EVENT_NAME:-}" == workflow_dispatch &&
       "${GITHUB_REPOSITORY:-}" == Chibbit-99/Symul-Browser &&
       "${GITHUB_REF:-}" == refs/heads/main &&
       "${GITHUB_ACTOR_ID:-}" =~ ^[1-9][0-9]*$ &&
       "$GITHUB_ACTOR_ID" == "${GITHUB_REPOSITORY_OWNER_ID:-}" &&
       -n "${GITHUB_REPOSITORY_OWNER:-}" &&
       "${GITHUB_TRIGGERING_ACTOR:-}" == "$GITHUB_REPOSITORY_OWNER" ]]
    ;;
  1:--read-only-main-push)
    [[ "${GITHUB_EVENT_NAME:-}" == push &&
       "${GITHUB_REPOSITORY:-}" == Chibbit-99/Symul-Browser &&
       "${GITHUB_REF:-}" == refs/heads/main &&
       "${RELEASE_MODE:-}" == test &&
       -n "${GITHUB_EVENT_PATH:-}" ]]
    jq -e --arg ref "$GITHUB_REF" --arg commit "$GITHUB_SHA" \
      --arg repo "$GITHUB_REPOSITORY" '
        .ref == $ref and .after == $commit and .deleted == false and .repository.full_name == $repo
      ' "$GITHUB_EVENT_PATH" >/dev/null
    ;;
  *) exit 2 ;;
esac
[[ "${GITHUB_SHA:-}" =~ ^[a-f0-9]{40}$ &&
   "${GITHUB_RUN_ID:-}" =~ ^[1-9][0-9]{0,19}$ &&
   "${GITHUB_REPOSITORY_ID:-}" =~ ^[1-9][0-9]*$ &&
   "${GITHUB_RUN_ATTEMPT:-}" =~ ^[1-9][0-9]*$ &&
   "$VERSION" =~ ^(0|[1-9][0-9]{0,8})\.(0|[1-9][0-9]{0,8})\.(0|[1-9][0-9]{0,8})$ &&
   "$ARTIFACT_ID" =~ ^[1-9][0-9]*$ &&
   "$ARTIFACT_DIGEST" =~ ^[a-f0-9]{64}$ ]]
case "${RELEASE_MODE:-}" in test|release|prerelease) ;; *) exit 2 ;; esac
if [[ "${1:-}" == --read-only-main-push ]]; then
  [[ "$ARTIFACT_NAME" == "debian13-ci-test-candidate-$GITHUB_RUN_ATTEMPT" ]]
  linux_artifact_prefix=linux-universal-test
else
  [[ "$ARTIFACT_NAME" =~ ^debian13-x86-64-production-candidate(-[1-9][0-9]*)?$ ]]
  linux_artifact_prefix=linux-universal
fi
[[ "$(git rev-parse HEAD)" == "$GITHUB_SHA" && -n "$GH_TOKEN" ]]

repo="repos/$GITHUB_REPOSITORY"
work="$RUNNER_TEMP/linux-universal-release"
mkdir "$work"

artifact() {
  local id="$1" name="$2" pin="$3" key="$4" digest
  gh api "$repo/actions/artifacts/$id" > "$work/$key-artifact.json"
  digest=$(jq -er --arg id "$id" --arg name "$name" --arg run "$GITHUB_RUN_ID" \
    --arg repo "$GITHUB_REPOSITORY_ID" --arg commit "$GITHUB_SHA" '
      select((.id | tostring) == $id and .name == $name and .expired == false and
        (.workflow_run.id | tostring) == $run and
        (.workflow_run.repository_id | tostring) == $repo and
        (.workflow_run.head_repository_id | tostring) == $repo and
        .workflow_run.head_branch == "main" and .workflow_run.head_sha == $commit) |
        .digest | select(type == "string" and test("^sha256:[a-f0-9]{64}$"))
    ' "$work/$key-artifact.json")
  [[ -z "$pin" || "$digest" == "sha256:$pin" ]]
  gh api "$repo/actions/artifacts/$id/zip" > "$work/$key.zip"
  printf '%s\n' "${digest#sha256:}" > "$work/$key.sha256"
}

artifact "$ARTIFACT_ID" "$ARTIFACT_NAME" "$ARTIFACT_DIGEST" candidate
python3 -BI scripts/debian-candidate-receipt.py check --work "$work" \
  --artifact-zip "$work/candidate.zip" --artifact-digest "sha256:$ARTIFACT_DIGEST" \
  --require-approved --commit "$GITHUB_SHA" --producer-run "$GITHUB_RUN_ID" --version "$VERSION"
assets="$work/candidate/assets"
grep -Fxq 'first-use-setup: only exact launcher frontend and owned desktop shortcut; no network or browser payload' "$assets/debian13-vm.log"
grep -Fxq 'first-use-launch: private PTY exact helper, synthetic transport, real stock bootstrap and restricted CEF descendant' "$assets/debian13-vm.log"
grep -Fxq 'first-use-reopen: actual stock GIO entry, retained cookie and selection, zero additional release fixture requests' "$assets/debian13-vm.log"

gh api --paginate "$repo/actions/runs/$GITHUB_RUN_ID/artifacts?per_page=100" |
  jq -es '[.[] | .artifacts[]]' > "$work/artifacts.json"
for key in ubuntu-24.04 ubuntu-26.04 launcher; do
  name="$linux_artifact_prefix-$key-$GITHUB_RUN_ATTEMPT"
  id=$(jq -er --arg name "$name" '
    map(select(.name == $name and .expired == false)) |
    select(length == 1) | .[0].id | tostring | select(test("^[1-9][0-9]*$"))
  ' "$work/artifacts.json")
  artifact "$id" "$name" "" "$key"
done
python3 -BI scripts/linux-universal-candidate.py --work "$work" --debian-assets "$assets" \
  --commit "$GITHUB_SHA" --version "$VERSION" --mode "$RELEASE_MODE" \
  --ubuntu24-digest "$(cat "$work/ubuntu-24.04.sha256")" \
  --ubuntu26-digest "$(cat "$work/ubuntu-26.04.sha256")" \
  --launcher-digest "$(cat "$work/launcher.sha256")"
