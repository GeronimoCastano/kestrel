#!/usr/bin/env bash
# Copies kesmath into mathlib/, where the compiler's tests check it. The copy is a
# pin: a change to the compiler cannot break the library without a failing test.
#
#   tools/pin_kesmath.sh [REF]     copy a tag, branch or commit (main by default)
#   tools/pin_kesmath.sh --check   compare the copy with the commit it names
set -euo pipefail
cd "$(dirname "$0")/.."
source="${KESMATH:-https://github.com/GeronimoCastano/kesmath.git}"
pin=mathlib/PINNED
folder=$(mktemp -d)
trap 'rm -rf "$folder"' EXIT

ref="${1:-main}"
if [ "$ref" = --check ]; then
  ref=$(cat "$pin")
fi
git clone --quiet "$source" "$folder"
git -C "$folder" checkout --quiet "$ref"

if [ "${1:-}" = --check ]; then
  status=0
  for file in "$folder"/*.kes "$folder"/SIMP.md "$folder"/STYLE.md; do
    cmp "$file" "mathlib/$(basename "$file")" || status=1
  done
  if [ "$(ls "$folder"/*.kes | wc -l)" -ne "$(ls mathlib/*.kes | wc -l)" ]; then
    echo "mathlib/ and kesmath have different files" >&2
    status=1
  fi
  exit "$status"
fi

if [ -n "$(git status --porcelain -- mathlib)" ]; then
  echo "mathlib/ has changes that are not committed; the copy would replace them" >&2
  exit 1
fi
rm -f mathlib/*.kes
cp "$folder"/*.kes "$folder"/SIMP.md "$folder"/STYLE.md mathlib/
git -C "$folder" rev-parse HEAD >"$pin"
echo "mathlib/ holds kesmath at $(cat "$pin")"
