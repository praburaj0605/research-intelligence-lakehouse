#!/usr/bin/env bash
# Installs a pinned Trivy release, verified by SHA-256 (TD-046).
# We do not use aquasecurity/trivy-action: in March 2026 76 of its 77 tags were
# force-pushed to a credential stealer, and Trivy 0.69.4–0.69.6 were malicious
# (GHSA-69fq-xp46-6x23). A fixed release checked against a pinned hash cannot
# be swapped under us. To upgrade: change both values from the release's
# trivy_<version>_checksums.txt.
set -euo pipefail
VERSION=0.76.2
SHA256=bc0fc726e017b8927a62b2d3531d7a84ee01769daf5c99ed866dced54089fdbf  # trivy_0.76.2_Linux-64bit.tar.gz
dest="${1:-/usr/local/bin}"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
curl -fsSL -o "$tmp/trivy.tgz" "https://github.com/aquasecurity/trivy/releases/download/v${VERSION}/trivy_${VERSION}_Linux-64bit.tar.gz"
echo "${SHA256}  $tmp/trivy.tgz" | sha256sum -c -
tar -xzf "$tmp/trivy.tgz" -C "$tmp" trivy
install -m 0755 "$tmp/trivy" "$dest/trivy"
"$dest/trivy" --version
