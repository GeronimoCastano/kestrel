#!/usr/bin/env bash
set -euo pipefail
K="${KESTREL:-./target/debug/kestrel}"
export K
status=0

# One process for each file, on every core. `--trusted` checks the file and also lists
# the proofs that it admits. It always exits 0, so read what it prints.
cores=$(getconf _NPROCESSORS_ONLN)
listing=$(printf '%s\n' mathlib/*.kes |
  xargs -P "$cores" -I{} sh -c '"$K" check --trusted --root mathlib "$1" 2>&1' _ {}) || status=1
printf '%s\n' "$listing"
if grep -q 'error\[' <<<"$listing"; then
  status=1
fi
checked=$(grep -c ': checked names and supported types' <<<"$listing" || true)
if [ "$checked" -ne "$(printf '%s\n' mathlib/*.kes | wc -l)" ]; then
  echo "some files of the library were not checked" >&2
  status=1
fi
if grep -q ': trusted ' <<<"$listing"; then
  echo "admitted proof in the library" >&2
  status=1
fi

# Banned words, outside comments.
if grep -rnE '^[^/]*\b(sorry|smt|axiom|opaque)\b' mathlib/*.kes; then
  echo "banned construct in the library" >&2
  status=1
fi

exit "$status"
