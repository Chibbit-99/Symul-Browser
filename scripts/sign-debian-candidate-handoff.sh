#!/bin/bash
# Run by the owner, on the machine that already controls the approved key.
set -euo pipefail
umask 077
[[ "$#" == 6 && "$5" =~ ^[A-F0-9]{40}$ ]] || {
  echo "usage: sign-debian-candidate-handoff.sh WORK_DIRECTORY APPROVED_MAIN_SHA APPROVED_RUN_ID APPROVED_VERSION APPROVED_PRIMARY_FINGERPRINT NEW_HANDOFF_DIRECTORY" >&2
  exit 2
}
work=$(realpath -- "$1")
fingerprint=$5
handoff=$(realpath -m -- "$6")
[[ "$handoff" != "$work/candidate/assets" && ! -e "$handoff" ]]
python3 -BI scripts/debian-candidate-receipt.py check --work "$work" --require-approved \
  --commit "$2" --producer-run "$3" --version "$4" >/dev/null
mkdir -m 700 -- "$handoff"
for file in install.sh SHA256SUMS; do
  gpg --armor --local-user "$fingerprint" --output "$handoff/$file.asc" \
      --detach-sign "$work/candidate/assets/$file"
done
gpg --armor --output "$handoff/debian-release-public.asc" --export "$fingerprint"
printf '%s\n' "$fingerprint" > "$handoff/debian-release-fingerprint.txt"
