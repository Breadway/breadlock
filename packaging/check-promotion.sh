#!/usr/bin/env bash
# A stable tag needs a release candidate on the same commit whose beta package
# was built at least 3 days ago.
set -euo pipefail

VERSION="$1"
MIN_AGE=$((3 * 24 * 3600))
DB_URL="${BETA_DB_URL:-https://git.breadway.dev/api/packages/Breadway/arch/breadlock-beta/x86_64/beta.db}"
head="$(git rev-parse HEAD)"
db="$(mktemp)"
trap 'rm -f "$db"' EXIT
curl -fsS "$DB_URL" -o "$db" || { echo "no beta packages published" >&2; exit 1; }

# Annotated tags list the commit on the ^{} line.
tags="$(git ls-remote --tags origin "v${VERSION}-rc.*" | awk -v c="$head" '$1 == c {sub("refs/tags/v","",$2); sub(/\^\{\}$/,"",$2); print $2}')"
for tag in $tags; do
  rc="${tag/-rc./rc}"
  built="$(tar -xOf "$db" "breadlock-${rc}-1/desc" 2>/dev/null | awk '/%BUILDDATE%/ {getline; print}')" || continue
  if [[ -n $built ]] && (($(date +%s) - built >= MIN_AGE)); then
    echo "promoting ${tag}"
    exit 0
  fi
done
echo "refusing v${VERSION}: no release candidate on ${head} has been in beta for 3 days" >&2
exit 1
