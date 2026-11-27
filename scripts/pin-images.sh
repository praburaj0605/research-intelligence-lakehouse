#!/usr/bin/env bash
# Pins every image listed in deploy/image-pin-exceptions.txt to the digest its
# tag points to now, rewriting `name:tag` to `name:tag@sha256:…` in the dev
# compose file and workflows, then removes the pinned names from the list.
# Needs registry access and `docker buildx` (GitHub-hosted runners have both).
set -euo pipefail
cd "$(dirname "$0")/.."
list=deploy/image-pin-exceptions.txt
files=(deploy/dev/compose.yaml .github/workflows/*.yml)
for name in $(grep -v '^\s*#' "$list" | awk 'NF {print $1}'); do
  esc=$(printf '%s' "$name" | sed 's/[.[\*^$/]/\\&/g')
  refs=$(grep -hoE "${esc}:[A-Za-z0-9._-]+(@sha256:[0-9a-f]{64})?" "${files[@]}" | sort -u || true)
  ok=1
  for ref in $refs; do
    [[ "$ref" == *@sha256:* ]] && continue
    digest=$(docker buildx imagetools inspect "$ref" --format '{{json .Manifest}}' | jq -r .digest)
    [[ "$digest" =~ ^sha256:[0-9a-f]{64}$ ]] || { echo "could not resolve $ref" >&2; ok=0; continue; }
    echo "$ref -> $digest"
    sed -i -E "s#${esc}:${ref#*:}([^@A-Za-z0-9._-]|$)#${ref}@${digest}\\1#g" "${files[@]}"
  done
  if [ "$ok" -eq 1 ]; then
    sed -i "\#^${esc}[[:space:]]#d" "$list"
  fi
done
scripts/check-image-pins.sh
