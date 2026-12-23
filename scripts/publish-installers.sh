#!/usr/bin/env bash
# Puts the installers in the given folder into releases/<version>/ and stages the change. Each file replaces only its
# own counterpart from any version, so one system's installers can be published while another's are still being built.
set -euo pipefail
from=$1
v=$(node -p "require('./package.json').version")
mkdir -p "releases/$v"
n=0
while IFS= read -r -d '' f; do
  name=$(basename "$f")
  case $name in *"$v"*) ;; *) echo "unexpected file: $name" >&2; exit 1 ;; esac
  rm -f releases/*/"${name%%"$v"*}"[0-9]*"${name#*"$v"}"
  cp "$f" "releases/$v/$name"
  n=$((n + 1))
done < <(find "$from" -type f -print0)
[ "$n" -gt 0 ] || { echo "no installers found in $from" >&2; exit 1; }
git add -A releases
