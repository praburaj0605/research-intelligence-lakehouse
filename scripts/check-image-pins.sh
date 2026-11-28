#!/usr/bin/env bash
# Fails when a container image is referenced by tag without a digest (TD-046).
# Checks: FROM lines in deploy/docker/*.Dockerfile, `image:` in the dev compose
# file and workflows, and images started with `docker run` in workflows.
# Dev/CI-only images listed in deploy/image-pin-exceptions.txt are allowed
# until scripts/pin-images.sh (run by .github/workflows/pin-images.yml) pins
# them; production Dockerfiles may never use an exception.
set -euo pipefail
cd "$(dirname "$0")/.."
exceptions=$(grep -v '^\s*#' deploy/image-pin-exceptions.txt | awk 'NF {print $1}')
fail=0
is_exception() { local name="${1%%:*}"; grep -qxF "$name" <<<"$exceptions"; }
report() { echo "::error file=$1::$2"; fail=1; }

# 1. Production Dockerfiles: every external FROM pinned, no exceptions.
for f in deploy/docker/*.Dockerfile; do
  stages=$(awk 'toupper($1)=="FROM" && toupper($(NF-1))=="AS" {print $NF}' "$f")
  while read -r ref; do
    [ -z "$ref" ] && continue
    [ "$ref" = scratch ] && continue
    grep -qxF "$ref" <<<"$stages" && continue
    [[ "$ref" == *@sha256:* ]] || report "$f" "unpinned base image: $ref"
    is_exception "$ref" && report "$f" "exception image used in a production Dockerfile: $ref"
  done < <(awk 'toupper($1)=="FROM" {for (i=2;i<=NF;i++) if ($i !~ /^--/) {print $i; break}}' "$f")
done

# 2. Compose and workflow `image:` keys, and `docker run` images in workflows.
refs() {
  grep -hoE '^\s*image:\s*&?[A-Za-z0-9_]*\s*[^ #]+' "$@" | sed -E 's/^\s*image:\s*(&[A-Za-z0-9_]+\s+)?//' || true
  # Image references on `docker run` lines and the lines that continue them.
  local f
  for f in "$@"; do
    grep -q 'docker run' "$f" || continue
    awk '/docker run/ {on=1} on {print} !/\\$/ {on=0}' "$f" \
      | grep -oE '(quay\.io|ghcr\.io|docker\.io|[a-z0-9-]+)/[a-z0-9._/-]+:[A-Za-z0-9._-]+(@sha256:[0-9a-f]{64})?' \
      | grep -vE '^(https?|actions|docker)/' || true
  done
}
for f in deploy/dev/compose*.yaml .github/workflows/*.yml; do
  while read -r ref; do
    [ -z "$ref" ] && continue
    case "$ref" in '*'*|*'${{'*|'$'*) continue ;; esac  # YAML aliases and expressions
    case "$ref" in *:ro|*:rw|*:z|*:Z) continue ;; esac  # volume mounts, not images
    [[ "$ref" == *@sha256:* ]] && continue
    [[ "$ref" == rdl-*:dev ]] && continue               # built locally from our Dockerfiles
    is_exception "$ref" && { echo "allowed (dev/CI exception, awaiting pin): $ref"; continue; }
    report "$f" "unpinned image: $ref"
  done < <(refs "$f" | sort -u)
done

[ "$fail" -eq 0 ] && echo "image pins OK"
exit "$fail"
