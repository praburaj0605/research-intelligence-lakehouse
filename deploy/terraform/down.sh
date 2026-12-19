#!/usr/bin/env bash
# down.sh <cloud> — destroy the Research Intelligence Lakehouse deployment.
#
# Usage:
#   deploy/terraform/down.sh aws
#   deploy/terraform/down.sh azure
#   deploy/terraform/down.sh gcp
#
# This permanently deletes all provisioned infrastructure including the bucket
# and all stored data. The bucket must be emptied first on AWS (versioned S3
# buckets require force_destroy=true or manual deletion).
set -euo pipefail

CLOUD="${1:-}"
if [[ -z "$CLOUD" ]]; then
  echo "Usage: $0 <aws|azure|gcp>" >&2; exit 1
fi
if [[ ! "$CLOUD" =~ ^(aws|azure|gcp)$ ]]; then
  echo "Unknown cloud '$CLOUD'. Must be aws, azure or gcp." >&2; exit 1
fi

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
TF_DIR="$SCRIPT_DIR/$CLOUD"

echo "==> WARNING: This will permanently destroy all $CLOUD resources."
echo "    Bucket data will be deleted. This cannot be undone."
read -r -p "    Type 'yes' to confirm: " CONFIRM
if [[ "$CONFIRM" != "yes" ]]; then
  echo "Aborted."; exit 1
fi

# Empty the bucket before destroy (Terraform can't destroy non-empty versioned buckets)
case "$CLOUD" in
  aws)
    BUCKET=$(terraform -chdir="$TF_DIR" output -raw s3_bucket 2>/dev/null || true)
    if [[ -n "$BUCKET" ]]; then
      echo "==> Emptying S3 bucket $BUCKET (all versions)…"
      aws s3api list-object-versions --bucket "$BUCKET" --output json \
        | jq -r '.Versions[]? | "--key \(.Key) --version-id \(.VersionId)"' \
        | xargs -I{} sh -c "aws s3api delete-object --bucket '$BUCKET' {} 2>/dev/null" || true
      aws s3api list-object-versions --bucket "$BUCKET" --output json \
        | jq -r '.DeleteMarkers[]? | "--key \(.Key) --version-id \(.VersionId)"' \
        | xargs -I{} sh -c "aws s3api delete-object --bucket '$BUCKET' {} 2>/dev/null" || true
    fi
    ;;
  gcp)
    BUCKET=$(terraform -chdir="$TF_DIR" output -raw gcs_bucket 2>/dev/null || true)
    if [[ -n "$BUCKET" ]]; then
      echo "==> Emptying GCS bucket gs://$BUCKET…"
      gsutil -m rm -r "gs://$BUCKET/**" 2>/dev/null || true
    fi
    ;;
  azure)
    # Azure storage account with HNS is handled by force_destroy in Terraform
    ;;
esac

echo "==> Running terraform destroy…"
cd "$TF_DIR"
terraform destroy -auto-approve

echo ""
echo "✓ All $CLOUD resources destroyed."
