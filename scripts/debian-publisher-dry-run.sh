#!/bin/bash
# Validate a Debian candidate locally. This command has no publishing operation.
set -euo pipefail
umask 077
[[ "$#" == 2 || "$#" == 7 ]] || {
  echo "usage: debian-publisher-dry-run.sh WORK_DIRECTORY --unsigned | WORK_DIRECTORY --signed APPROVED_MAIN_SHA APPROVED_RUN_ID APPROVED_VERSION PUBLIC_KEY APPROVED_FINGERPRINT" >&2
  exit 2
}
work=$(realpath -- "$1")
assets="$work/candidate/assets"
case "$2" in
  --unsigned)
    [[ "$#" == 2 ]]
    python3 -BI scripts/debian-candidate-receipt.py check --work "$work" >/dev/null
    echo 'Unsigned artifact-only dry run passed. Publisher gate remains closed pending production signatures.'
    ;;
  --signed)
    [[ "$#" == 7 && "$7" =~ ^[A-F0-9]{40}$ ]]
    python3 -BI scripts/debian-candidate-receipt.py check --work "$work" --require-approved \
      --commit "$3" --producer-run "$4" --version "$5" >/dev/null
    keyring=$(mktemp -d)
    trap 'rm -rf -- "$keyring"' EXIT
    gpg --homedir "$keyring" --batch --import "$6"
    primary=$(gpg --homedir "$keyring" --batch --with-colons --list-keys |
      awk -F : '$1 == "pub" { primary = 1; next } primary && $1 == "fpr" { print $10; primary = 0 }')
    [[ "$primary" == "$7" ]] || { echo "Unexpected OpenPGP primary fingerprint." >&2; exit 1; }
    for file in install.sh SHA256SUMS; do
      signature="$assets/$file.asc"
      [[ -s "$signature" && ! -L "$signature" ]]
      status=$(gpg --homedir "$keyring" --batch --status-fd=1 --verify "$signature" "$assets/$file")
      printf '%s\n' "$status" | awk -v fingerprint="$7" '
        $2 ~ /^(BADSIG|ERRSIG|EXPSIG|EXPKEYSIG|REVKEYSIG|KEYEXPIRED|SIGEXPIRED)$/ { invalid = 1 }
        $2 == "VALIDSIG" { count++; if ($3 != fingerprint && $NF != fingerprint) invalid = 1 }
        END { exit !(count == 1 && !invalid) }
      '
    done
    echo 'Signed Debian publisher dry run passed. No tag, deployment or release was made.'
    ;;
  *) exit 2 ;;
esac
