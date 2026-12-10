#!/bin/bash
# Validate a Debian candidate locally. This command has no publishing operation.
set -euo pipefail
umask 077
[[ "$#" == 2 || "$#" == 4 ]] || {
  echo "usage: debian-publisher-dry-run.sh WORK_DIRECTORY --unsigned | WORK_DIRECTORY --signed PUBLIC_KEY APPROVED_FINGERPRINT" >&2
  exit 2
}
work=$(realpath -- "$1")
assets="$work/candidate/assets"
receipt=$(python3 -BI scripts/debian-candidate-receipt.py check --work "$work")
case "$2" in
  --unsigned)
    [[ "$#" == 2 ]]
    echo 'Unsigned artifact-only dry run passed. Publisher gate remains closed pending production signatures.'
    ;;
  --signed)
    [[ "$#" == 4 && "$4" =~ ^[A-F0-9]{40}$ ]]
    printf '%s' "$receipt" | python3 -c 'import json,sys; sys.exit(json.load(sys.stdin)["mode"] != "protected")'
    keyring=$(mktemp -d)
    trap 'rm -rf -- "$keyring"' EXIT
    gpg --homedir "$keyring" --batch --import "$3"
    primary=$(gpg --homedir "$keyring" --batch --with-colons --list-keys |
      awk -F : '$1 == "pub" { primary = 1; next } primary && $1 == "fpr" { print $10; primary = 0 }')
    [[ "$primary" == "$4" ]]
    for file in install.sh SHA256SUMS; do
      signature="$assets/$file.asc"
      [[ -s "$signature" && ! -L "$signature" ]]
      status=$(gpg --homedir "$keyring" --batch --status-fd=1 --verify "$signature" "$assets/$file")
      printf '%s\n' "$status" | awk -v fingerprint="$4" '
        $2 ~ /^(BADSIG|ERRSIG|EXPSIG|EXPKEYSIG|REVKEYSIG|KEYEXPIRED|SIGEXPIRED)$/ { invalid = 1 }
        $2 == "VALIDSIG" { count++; if ($3 != fingerprint && $NF != fingerprint) invalid = 1 }
        END { exit !(count == 1 && !invalid) }
      '
    done
    echo 'Signed Debian publisher dry run passed. No tag, deployment or release was made.'
    ;;
  *) exit 2 ;;
esac
