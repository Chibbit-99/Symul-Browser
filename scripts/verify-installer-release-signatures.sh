#!/bin/bash
# The owner pin comes from repository settings, never from the candidate.
set -euo pipefail
[[ "$SYMUL_RELEASE_APPROVER_FINGERPRINT" =~ ^[A-F0-9]{40}$ ]]
workspace=$(mktemp -d)
trap 'rm -rf -- "$workspace"' EXIT
gpg --homedir "$workspace" --batch --import <<< "$SYMUL_RELEASE_APPROVER_KEY"
fingerprint=$(gpg --homedir "$workspace" --batch --with-colons --list-keys |
  awk -F : '$1 == "pub" { primary = 1; next } primary && $1 == "fpr" { print $10; primary = 0 }')
[[ "$fingerprint" == "$SYMUL_RELEASE_APPROVER_FINGERPRINT" ]]
for file in release-approval.json install.sh targets.json; do
    gpg --homedir "$workspace" --batch --verify "$1/$file.asc" "$1/$file"
done
